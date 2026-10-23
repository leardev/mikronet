using System.Collections.Concurrent;
using System.Net;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services.Ids;

/// <summary>
/// Downloads public threat-intel blocklists (IPs, CIDRs and domains), caches them next to the
/// GeoIP database and matches peers against them in memory. Each feed can be turned off in
/// Settings ("ids.feed.&lt;id&gt;.enabled"); a disabled feed is dropped from memory.
/// </summary>
public sealed partial class ThreatIntelService(
    IServiceScopeFactory scopeFactory,
    IHttpClientFactory httpClientFactory,
    IConfiguration config,
    ILogger<ThreatIntelService> logger,
    ModuleSettings? modules = null,
    CredentialProtectionService? credentials = null) : BackgroundService, IThreatIntelLookup
{
    public enum FeedKind { Ip, Domain }
    public enum FeedFormat { Plain, SpamhausJson, Hosts, Onionoo, UrlhausCsv, ThreatFoxJson }

    /// <param name="Urls">May contain <see cref="AuthKeyPlaceholder"/>: such a feed needs the abuse.ch Auth-Key.</param>
    public sealed record FeedDefinition(
        string Id, string Name, string Description, FeedKind Kind, FeedFormat Format,
        IdsSeverity Severity, string Category, string[] Urls, string InfoUrl)
    {
        public bool RequiresAuthKey => Urls.Any(u => u.Contains(AuthKeyPlaceholder, StringComparison.Ordinal));
    }

    /// <summary>
    /// abuse.ch retired its anonymous downloads (they answer 410 Gone): datasets now need a free
    /// Auth-Key from https://auth.abuse.ch/, which goes into the URL path. Stored encrypted.
    /// </summary>
    public const string AuthKeyPlaceholder = "{authKey}";
    public const string AbuseChAuthKeySetting = "ids.feed.abusech.authKey";

    public sealed record FeedStatus(FeedDefinition Feed, bool Enabled, int Entries, DateTime? UpdatedAt, string? Error);

    public static readonly IReadOnlyList<FeedDefinition> Feeds =
    [
        new("spamhaus-drop", "Spamhaus DROP", "Netblocks hijacked or leased by spam and cybercrime operations. Free for non-commercial use.",
            FeedKind.Ip, FeedFormat.SpamhausJson, IdsSeverity.Critical, "hijacked",
            ["https://www.spamhaus.org/drop/drop_v4.json", "https://www.spamhaus.org/drop/drop_v6.json"], "https://www.spamhaus.org/blocklists/do-not-route-or-peer/"),
        new("firehol-level1", "FireHOL Level 1", "Aggregate of the most reliable attack/abuse lists, safe for blocking.",
            FeedKind.Ip, FeedFormat.Plain, IdsSeverity.Warning, "abuse",
            ["https://raw.githubusercontent.com/firehol/blocklist-ipsets/master/firehol_level1.netset"], "https://iplists.firehol.org/?ipset=firehol_level1"),
        new("feodo", "abuse.ch Feodo Tracker", "Botnet command-and-control servers (Dridex, Emotet, QakBot…).",
            FeedKind.Ip, FeedFormat.Plain, IdsSeverity.Critical, "botnet-c2",
            ["https://feodotracker.abuse.ch/downloads/ipblocklist.txt"], "https://feodotracker.abuse.ch/"),
        new("urlhaus", "abuse.ch URLhaus", "Hosts currently distributing malware. Needs a free abuse.ch Auth-Key.",
            FeedKind.Domain, FeedFormat.UrlhausCsv, IdsSeverity.Critical, "malware",
            [$"https://urlhaus-api.abuse.ch/v2/files/exports/{AuthKeyPlaceholder}/recent.csv"], "https://urlhaus.abuse.ch/"),
        new("threatfox", "abuse.ch ThreatFox", "Domains of malware C2 and payload infrastructure. Needs a free abuse.ch Auth-Key.",
            FeedKind.Domain, FeedFormat.ThreatFoxJson, IdsSeverity.Critical, "malware",
            [$"https://threatfox-api.abuse.ch/v2/files/exports/{AuthKeyPlaceholder}/recent.json"], "https://threatfox.abuse.ch/"),
        new("tor-exit", "Tor exit nodes", "Addresses that relay Tor traffic to the internet — inbound connections from these are anonymous.",
            FeedKind.Ip, FeedFormat.Plain, IdsSeverity.Info, "tor-exit",
            ["https://check.torproject.org/torbulkexitlist"], "https://metrics.torproject.org/"),
        new("tor-relay", "Tor relays", "OR ports of all running Tor relays — outbound connections to these mean a Tor client on the LAN. Other services on the same host (often a Bitcoin node) don't match.",
            FeedKind.Ip, FeedFormat.Onionoo, IdsSeverity.Warning, "tor-relay",
            ["https://onionoo.torproject.org/details?type=relay&running=true&fields=or_addresses"], "https://metrics.torproject.org/"),
    ];

    public static readonly TimeSpan RefreshInterval = TimeSpan.FromHours(6);

    // Shared hosting that occasionally lands on malware host lists; a listing there must not flag the whole platform
    private static readonly HashSet<string> SharedHosts = new(StringComparer.OrdinalIgnoreCase)
    {
        "github.com", "githubusercontent.com", "raw.githubusercontent.com", "google.com", "drive.google.com",
        "docs.google.com", "dropbox.com", "dl.dropboxusercontent.com", "discord.com", "discordapp.com",
        "cdn.discordapp.com", "onedrive.live.com", "1drv.ms", "bitbucket.org", "gitlab.com", "mediafire.com",
        "pastebin.com", "sharepoint.com", "amazonaws.com", "cloudfront.net", "azureedge.net", "windows.net",
    };

    private sealed class FeedState
    {
        public IpRangeSet Ips = IpRangeSet.Empty;
        // Port-aware feeds (Tor relays): canonical IP → advertised ports; when set, Ips is unused
        public Dictionary<string, HashSet<int>>? Endpoints;
        public HashSet<string> Domains = new(StringComparer.OrdinalIgnoreCase);
        public int Entries;
        public DateTime? UpdatedAt;
        public string? Error;
        public bool Loaded;
    }

    private readonly ConcurrentDictionary<string, FeedState> _states = new();
    private volatile HashSet<string> _enabled = [];
    private readonly SemaphoreSlim _refreshGate = new(1, 1);
    private readonly SemaphoreSlim _wake = new(0, 1);
    private int _forcePending;

    [GeneratedRegex(@"""cidr""\s*:\s*""([^""]+)""")]
    private static partial Regex SpamhausCidrRegex();

    // The array holds quoted strings that themselves contain brackets ("[2001:db8::1]:9001")
    [GeneratedRegex(@"""or_addresses""\s*:\s*\[((?:\s*""[^""]*""\s*,?)*)\s*\]")]
    private static partial Regex OnionooAddressesRegex();

    [GeneratedRegex(@"""([^""]+)""")]
    private static partial Regex QuotedRegex();

    private string CacheDirectory =>
        config["ThreatIntel:CachePath"]
        ?? Path.Combine(Path.GetDirectoryName(config["GeoIp:MmdbPath"] ?? "") is { Length: > 0 } dir ? dir : Path.GetTempPath(), "threat-intel");

    public static string SettingKey(string feedId) => $"ids.feed.{feedId}.enabled";

    protected override async Task ExecuteAsync(CancellationToken stoppingToken)
    {
        await Task.Delay(TimeSpan.FromSeconds(20), stoppingToken);
        while (!stoppingToken.IsCancellationRequested)
        {
            var wait = TimeSpan.FromMinutes(30);
            try
            {
                // Feeds only serve the IDS; re-check soon so enabling Security doesn't wait half an hour
                if (modules != null && !(await modules.GetAsync(stoppingToken)).Security)
                    wait = TimeSpan.FromMinutes(1);
                else
                    await RefreshAsync(force: Interlocked.Exchange(ref _forcePending, 0) == 1, stoppingToken);
            }
            catch (Exception ex) when (ex is not OperationCanceledException)
            {
                logger.LogWarning(ex, "Threat-intel refresh failed");
            }
            await _wake.WaitAsync(wait, stoppingToken);
        }
    }

    /// <summary>Wakes the background loop (e.g. after a feed was toggled) instead of refreshing on the caller's thread.</summary>
    public void RequestRefresh(bool force)
    {
        if (force) Volatile.Write(ref _forcePending, 1);
        if (_wake.CurrentCount == 0)
        {
            try { _wake.Release(); }
            catch (SemaphoreFullException) { /* already signalled */ }
        }
    }

    private volatile string? _abuseChAuthKey;

    /// <summary>Whether an abuse.ch Auth-Key is configured (the key itself never leaves the service).</summary>
    public bool HasAbuseChAuthKey => _abuseChAuthKey != null;

    public IReadOnlyList<FeedStatus> GetStatus()
    {
        var enabled = _enabled;
        return [.. Feeds.Select(f =>
        {
            _states.TryGetValue(f.Id, out var s);
            return new FeedStatus(f, enabled.Contains(f.Id), s?.Entries ?? 0, s?.UpdatedAt, s?.Error);
        })];
    }

    /// <summary>Re-reads the enabled flags and downloads stale (or, with force, all) enabled feeds.</summary>
    public async Task RefreshAsync(bool force, CancellationToken ct)
    {
        await _refreshGate.WaitAsync(ct);
        try
        {
            using (var scope = scopeFactory.CreateScope())
            {
                var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
                var settings = await db.AppSettings
                    .Where(s => s.Key.StartsWith("ids.feed."))
                    .ToDictionaryAsync(s => s.Key, s => s.Value, ct);
                _enabled = [.. Feeds.Where(f => settings.GetValueOrDefault(SettingKey(f.Id), "true") == "true").Select(f => f.Id)];
                _abuseChAuthKey = settings.TryGetValue(AbuseChAuthKeySetting, out var protectedKey) && credentials != null
                    ? UnprotectOrNull(protectedKey)
                    : null;
            }

            foreach (var feed in Feeds)
            {
                if (!_enabled.Contains(feed.Id))
                {
                    _states.TryRemove(feed.Id, out _);
                    continue;
                }
                await RefreshFeedAsync(feed, force, ct);
            }
        }
        finally
        {
            _refreshGate.Release();
        }
    }

    private async Task RefreshFeedAsync(FeedDefinition feed, bool force, CancellationToken ct)
    {
        _states.TryGetValue(feed.Id, out var current);
        var path = Path.Combine(CacheDirectory, feed.Id + ".txt");
        var fileAge = File.Exists(path) ? DateTime.UtcNow - File.GetLastWriteTimeUtc(path) : (TimeSpan?)null;

        if (!force && fileAge < RefreshInterval)
        {
            if (current?.Loaded == true) return;
            try
            {
                var cached = Parse(feed, await File.ReadAllTextAsync(path, ct), File.GetLastWriteTimeUtc(path));
                if (cached.Entries > 0)
                {
                    _states[feed.Id] = cached;
                    return;
                }
            }
            catch (Exception ex) when (ex is not OperationCanceledException)
            {
                logger.LogDebug(ex, "Could not read cached feed {Feed}", feed.Id);
            }
        }

        try
        {
            var authKey = _abuseChAuthKey;
            if (feed.RequiresAuthKey && authKey == null)
                throw new InvalidOperationException("Needs a free abuse.ch Auth-Key (auth.abuse.ch) — abuse.ch no longer serves this list anonymously");

            var http = httpClientFactory.CreateClient("ThreatIntel");
            var body = new StringBuilder();
            foreach (var url in feed.Urls)
                body.AppendLine(await http.GetStringAsync(url.Replace(AuthKeyPlaceholder, Uri.EscapeDataString(authKey ?? ""), StringComparison.Ordinal), ct));
            var content = body.ToString();
            // Parsed into a fresh state and swapped in whole, so a broken download never empties a working feed
            var fresh = Parse(feed, content, DateTime.UtcNow);
            if (fresh.Entries == 0) throw new InvalidDataException("Feed parsed to zero entries");
            _states[feed.Id] = fresh;

            try
            {
                Directory.CreateDirectory(CacheDirectory);
                await File.WriteAllTextAsync(path, content, ct);
            }
            catch (Exception ex) when (ex is not OperationCanceledException)
            {
                // Read-only filesystem: the feed still works, it just re-downloads after a restart
                logger.LogDebug(ex, "Could not cache feed {Feed} to {Path}", feed.Id, path);
            }
            logger.LogInformation("Threat-intel feed {Feed} loaded: {Count} entries", feed.Id, fresh.Entries);
        }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            logger.LogWarning("Threat-intel feed {Feed} download failed: {Error}", feed.Id, ex.Message);
            var state = current ?? new FeedState();
            // A stale cache is better than nothing
            if (!state.Loaded && File.Exists(path))
            {
                try { state = Parse(feed, await File.ReadAllTextAsync(path, ct), File.GetLastWriteTimeUtc(path)); }
                catch (Exception readEx) when (readEx is not OperationCanceledException) { logger.LogDebug(readEx, "Could not read cached feed {Feed}", feed.Id); }
            }
            state.Error = ex.Message.Length > 300 ? ex.Message[..300] : ex.Message;
            _states[feed.Id] = state;
        }
    }

    private string? UnprotectOrNull(string protectedKey)
    {
        try { return string.IsNullOrWhiteSpace(protectedKey) ? null : credentials!.Unprotect(protectedKey); }
        catch (Exception ex)
        {
            logger.LogWarning(ex, "Stored abuse.ch Auth-Key could not be decrypted; set it again on the Security page");
            return null;
        }
    }

    private static FeedState Parse(FeedDefinition feed, string content, DateTime updatedAt)
    {
        var state = new FeedState { UpdatedAt = updatedAt, Loaded = true };
        if (feed.Format == FeedFormat.Onionoo)
        {
            // Relays share hosts with other services; only their advertised OR endpoints identify Tor traffic
            var endpoints = new Dictionary<string, HashSet<int>>(StringComparer.OrdinalIgnoreCase);
            foreach (var (ip, port) in ParseOnionooEndpoints(content))
            {
                if (!IPAddress.TryParse(ip, out var addr) || !NetworkHelpers.IsPublicIp(addr)) continue;
                var key = addr.ToString();
                if (!endpoints.TryGetValue(key, out var ports)) endpoints[key] = ports = [];
                if (ports.Add(port)) state.Entries++;
            }
            state.Endpoints = endpoints;
        }
        else if (feed.Kind == FeedKind.Ip)
        {
            var builder = new IpRangeSet.Builder();
            foreach (var entry in ParseEntries(feed.Format, content)) builder.Add(entry);
            state.Ips = builder.Build();
            state.Entries = builder.Count;
        }
        else
        {
            foreach (var entry in ParseEntries(feed.Format, content))
            {
                var d = entry.Trim().TrimEnd('.').ToLowerInvariant();
                if (d.Length == 0 || !d.Contains('.') || d == "localhost" || IPAddress.TryParse(d, out _)) continue;
                if (SharedHosts.Contains(d) || SharedHosts.Contains(DnsAnalyzer.BaseDomain(d))) continue;
                state.Domains.Add(d);
            }
            state.Entries = state.Domains.Count;
        }
        return state;
    }

    public static IEnumerable<string> ParseEntries(FeedFormat format, string content)
    {
        switch (format)
        {
            case FeedFormat.SpamhausJson:
                foreach (Match m in SpamhausCidrRegex().Matches(content)) yield return m.Groups[1].Value;
                yield break;

            case FeedFormat.Onionoo:
                foreach (var (ip, _) in ParseOnionooEndpoints(content)) yield return ip;
                yield break;

            case FeedFormat.UrlhausCsv:
                foreach (var host in ParseUrlhausCsv(content)) yield return host;
                yield break;

            case FeedFormat.ThreatFoxJson:
                foreach (var host in ParseThreatFoxJson(content)) yield return host;
                yield break;

            default:
                foreach (var raw in content.Split('\n'))
                {
                    var line = raw;
                    var hash = line.IndexOfAny(['#', ';']);
                    if (hash >= 0) line = line[..hash];
                    var tokens = line.Split([' ', '\t', ','], StringSplitOptions.RemoveEmptyEntries);
                    if (tokens.Length == 0) continue;
                    if (format == FeedFormat.Hosts)
                    {
                        // "127.0.0.1  evil.example" — the first column is the sinkhole address
                        if (tokens.Length >= 2) yield return tokens[1];
                    }
                    else
                    {
                        yield return tokens[0];
                    }
                }
                yield break;
        }
    }

    /// <summary>
    /// Hosts of the URLs still online in a URLhaus export:
    /// "id","dateadded","url","url_status","last_online","threat","tags","urlhaus_link","reporter".
    /// The export also lists URLs already taken down; only "online" ones are current.
    /// </summary>
    public static IEnumerable<string> ParseUrlhausCsv(string content)
    {
        foreach (var raw in content.Split('\n'))
        {
            var line = raw.Trim();
            if (line.Length == 0 || line[0] == '#') continue;
            var fields = line.Split("\",\"");
            if (fields.Length < 4) continue;
            var url = fields[2].Trim('"');
            var status = fields[3].Trim('"');
            if (!status.Equals("online", StringComparison.OrdinalIgnoreCase)) continue;
            if (Uri.TryCreate(url, UriKind.Absolute, out var uri) && uri.Host.Length > 0) yield return uri.Host;
        }
    }

    /// <summary>
    /// Domains from a ThreatFox JSON export: an object of id → [ioc…]. Domain IOCs give their value,
    /// URL IOCs their host; IP:port and hash IOCs do not name a domain.
    /// </summary>
    public static IEnumerable<string> ParseThreatFoxJson(string content)
    {
        using var doc = JsonDocument.Parse(content);
        var hosts = new List<string>();
        if (doc.RootElement.ValueKind != JsonValueKind.Object) return hosts;
        foreach (var entry in doc.RootElement.EnumerateObject())
        {
            if (entry.Value.ValueKind != JsonValueKind.Array) continue;
            foreach (var ioc in entry.Value.EnumerateArray())
            {
                if (!ioc.TryGetProperty("ioc_type", out var typeEl) || !ioc.TryGetProperty("ioc_value", out var valueEl)) continue;
                var value = valueEl.GetString();
                if (string.IsNullOrWhiteSpace(value)) continue;
                switch (typeEl.GetString())
                {
                    case "domain":
                        hosts.Add(value.Trim());
                        break;
                    case "url" when Uri.TryCreate(value.Trim(), UriKind.Absolute, out var uri) && uri.Host.Length > 0:
                        hosts.Add(uri.Host);
                        break;
                }
            }
        }
        return hosts;
    }

    /// <summary>"or_addresses" endpoints from an Onionoo details document: "1.2.3.4:9001", "[2001:db8::1]:443".</summary>
    public static IEnumerable<(string Ip, int Port)> ParseOnionooEndpoints(string content)
    {
        foreach (Match list in OnionooAddressesRegex().Matches(content))
        {
            foreach (Match q in QuotedRegex().Matches(list.Groups[1].Value))
            {
                var endpoint = q.Groups[1].Value;
                var colon = endpoint.LastIndexOf(':');
                if (colon <= 0 || !int.TryParse(endpoint[(colon + 1)..], out var port)) continue;
                var host = endpoint[..colon];
                if (host.StartsWith('[') && host.EndsWith(']')) host = host[1..^1];
                yield return (host, port);
            }
        }
    }

    public IReadOnlyList<ThreatMatch> MatchIp(string ip, int? port = null)
    {
        if (!IPAddress.TryParse(ip, out var addr) || !NetworkHelpers.IsPublicIp(addr)) return [];
        List<ThreatMatch>? matches = null;
        string? canonical = null;
        foreach (var feed in Feeds)
        {
            if (feed.Kind != FeedKind.Ip || !_states.TryGetValue(feed.Id, out var state) || !state.Loaded) continue;
            var hit = state.Endpoints is { } endpoints
                ? port is int p && endpoints.TryGetValue(canonical ??= addr.ToString(), out var ports) && ports.Contains(p)
                : state.Ips.Contains(addr);
            if (hit)
                (matches ??= []).Add(new ThreatMatch(feed.Id, feed.Name, feed.Severity, feed.Category));
        }
        return matches ?? (IReadOnlyList<ThreatMatch>)[];
    }

    public IReadOnlyList<ThreatMatch> MatchDomain(string domain)
    {
        List<ThreatMatch>? matches = null;
        foreach (var feed in Feeds)
        {
            if (feed.Kind != FeedKind.Domain || !_states.TryGetValue(feed.Id, out var state) || !state.Loaded) continue;
            if (ContainsDomainOrParent(state.Domains, domain))
                (matches ??= []).Add(new ThreatMatch(feed.Id, feed.Name, feed.Severity, feed.Category));
        }
        return matches ?? (IReadOnlyList<ThreatMatch>)[];
    }

    public static bool ContainsDomainOrParent(HashSet<string> set, string domain)
    {
        if (set.Count == 0) return false;
        // Span lookups: this runs per DNS query and per named flow, so no substring allocations
        if (!set.TryGetAlternateLookup<ReadOnlySpan<char>>(out var lookup))
            lookup = new HashSet<string>(set, StringComparer.OrdinalIgnoreCase).GetAlternateLookup<ReadOnlySpan<char>>();
        var d = domain.AsSpan().TrimEnd('.');
        while (true)
        {
            if (lookup.Contains(d)) return true;
            var dot = d.IndexOf('.');
            // Stop before the bare TLD
            if (dot < 0 || d[(dot + 1)..].IndexOf('.') < 0) return false;
            d = d[(dot + 1)..];
        }
    }
}
