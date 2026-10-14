using MikrotikNetwork.Api.Models;
using static MikrotikNetwork.Api.Services.Ids.IdsRuleCatalog;
using static MikrotikNetwork.Api.Services.Ids.IdsText;

namespace MikrotikNetwork.Api.Services.Ids;

/// <summary>Who an IP-only event (DNS query, log line) belongs to, resolved from the client roster.</summary>
public sealed record IdsClientRef(string Key, string? Mac, string Label);

/// <summary>
/// Looks at the DNS query stream from the router's syslog: blocklisted domains, tunnelling
/// (many long unique subdomains of one domain) and DGA-style random domains. Keeps small
/// tumbling windows per client; call <see cref="Prune"/> periodically to bound memory.
/// </summary>
public sealed class DnsAnalyzer(IThreatIntelLookup intel, Func<string, IdsClientRef> resolveClient)
{
    public static readonly TimeSpan TunnelWindow = TimeSpan.FromMinutes(5);
    public static readonly TimeSpan DgaWindow = TimeSpan.FromMinutes(10);
    public const int TunnelUniqueNames = 100;
    public const double TunnelAvgLength = 20;
    public const int DgaDomains = 10;
    public const int MinTunnelLabelLength = 10;
    private const int MaxNamesPerWindow = TunnelUniqueNames * 4;
    private const int MaxTrackedKeys = 20_000;

    // Legitimate services that encode data in DNS labels (AV reputation lookups, DNSBLs, CDNs)
    private static readonly HashSet<string> TunnelAllowlist = new(StringComparer.OrdinalIgnoreCase)
    {
        "sophosxl.net", "mcafee.com", "e5.sk", "eset.com", "trendmicro.com", "spamhaus.org",
        "surbl.org", "spamcop.net", "barracudacentral.org", "sorbs.net", "uribl.com",
        "mailspike.net", "senderbase.org", "akamaiedge.net", "akadns.net", "akamai.net",
        "cloudfront.net", "amazonaws.com", "apple.com", "icloud.com", "microsoft.com",
        "windows.net", "azure.com", "googleapis.com", "gvt1.com", "1e100.net", "dnswl.org",
    };

    private static readonly string[] LocalSuffixes = [".local", ".lan", ".home.arpa", ".internal", ".localdomain", ".home", ".arpa"];

    private static readonly HashSet<string> SecondLevelLabels = ["co", "com", "net", "org", "gov", "ac", "edu", "ne", "or", "go", "gob", "nic", "mil"];

    private readonly Lock _lock = new();
    private readonly Dictionary<(string Client, string Base), TunnelState> _tunnel = [];
    private readonly Dictionary<string, DgaState> _dga = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, (DateTime LastSeen, HashSet<string> Clients)> _recent = new(StringComparer.OrdinalIgnoreCase);

    private sealed class TunnelState(DateTime start)
    {
        public DateTime Start = start;
        public readonly HashSet<string> Names = new(StringComparer.OrdinalIgnoreCase);
        public long TotalLength;
    }

    private sealed class DgaState(DateTime start)
    {
        public DateTime Start = start;
        public readonly HashSet<string> Domains = new(StringComparer.OrdinalIgnoreCase);
    }

    /// <summary>Approximate registrable domain: last two labels, or three for "co.uk"-style suffixes.</summary>
    public static string BaseDomain(string domain)
    {
        var labels = domain.Split('.');
        if (labels.Length <= 2) return domain;
        if (labels[^1].Length == 2 && SecondLevelLabels.Contains(labels[^2]))
            return string.Join('.', labels[^3..]);
        return labels[^2] + "." + labels[^1];
    }

    public static double Entropy(string s)
    {
        if (s.Length == 0) return 0;
        var counts = new Dictionary<char, int>();
        foreach (var ch in s) counts[ch] = counts.GetValueOrDefault(ch) + 1;
        double h = 0;
        foreach (var n in counts.Values)
        {
            var p = (double)n / s.Length;
            h -= p * Math.Log2(p);
        }
        return h;
    }

    /// <summary>
    /// A registrable label that looks machine-generated: long, high-entropy and either short on
    /// vowels or heavy on digits. "stackoverflow" passes the entropy bar but has too many vowels.
    /// </summary>
    public static bool LooksGenerated(string label)
    {
        if (label.Length < 12 || label.Any(ch => !char.IsAsciiLetterOrDigit(ch))) return false;
        if (Entropy(label) < 3.4) return false;
        var vowels = label.Count(ch => "aeiou".Contains(ch));
        var digits = label.Count(char.IsAsciiDigit);
        var letters = label.Length - digits;
        var vowelRatio = letters == 0 ? 0 : (double)vowels / letters;
        return vowelRatio < 0.25 || (double)digits / label.Length >= 0.3;
    }

    public IReadOnlyList<IdsFinding> Observe(string clientIp, string domain, string queryType, DateTime now)
    {
        domain = domain.Trim().TrimEnd('.').ToLowerInvariant();
        if (domain.Length == 0 || !domain.Contains('.')) return [];
        foreach (var suffix in LocalSuffixes)
            if (domain.EndsWith(suffix, StringComparison.Ordinal)) return [];

        List<IdsFinding>? findings = null;
        var client = resolveClient(clientIp);
        IdsFinding Base(string key, string rule, IdsSeverity sev, string title, string detail) =>
            new(key, rule, sev, title, detail)
            {
                ClientKey = client.Key,
                ClientIp = clientIp,
                ClientMac = client.Mac,
                Evidence = [new IdsEvidence(now, ClientIp: clientIp, Domain: domain, Note: queryType)],
                AppendEvidence = true,
            };

        var matches = intel.MatchDomain(domain);
        if (matches.Count > 0)
        {
            (findings ??= []).Add(Base($"dns-intel|{client.Key}|{domain}", DnsThreat, matches.Max(m => m.Severity),
                "Blocklisted domain lookup",
                $"{client.Label} looked up {domain} — listed by {string.Join(", ", matches.Select(m => m.FeedName).Distinct())}") with
            { PeerDomain = domain });
        }

        var baseDomain = BaseDomain(domain);
        lock (_lock)
        {
            if (_recent.Count < MaxTrackedKeys || _recent.ContainsKey(domain))
            {
                if (!_recent.TryGetValue(domain, out var r)) r = (now, new HashSet<string>(StringComparer.OrdinalIgnoreCase));
                if (r.Clients.Count < 5) r.Clients.Add(clientIp);
                _recent[domain] = (now, r.Clients);
            }

            // Tunnelling: what varies is the part left of the registrable domain. Short labels
            // (www, api, cdn…) can't carry a payload, and skipping them keeps the state small.
            var subLength = domain.Length - baseDomain.Length - 1;
            if (subLength >= MinTunnelLabelLength && !TunnelAllowlist.Contains(baseDomain)
                && TrackTunnel(clientIp, baseDomain, domain[..subLength], now) is { } stats
                && stats.Unique >= TunnelUniqueNames && stats.AvgLength >= TunnelAvgLength)
            {
                (findings ??= []).Add(Base($"dns-tunnel|{client.Key}|{baseDomain}", DnsTunnel, IdsSeverity.Warning,
                    "Possible DNS tunnelling",
                    $"{client.Label} queried {Plural(stats.Unique, "unique subdomain")} of {baseDomain} (avg {stats.AvgLength:0} chars) within {TunnelWindow.TotalMinutes:0} minutes") with
                { PeerDomain = baseDomain, Metric = stats.Unique });
            }

            var dot = baseDomain.IndexOf('.');
            if (dot >= 12 && LooksGenerated(baseDomain[..dot]))
            {
                if (!_dga.TryGetValue(clientIp, out var dga) || now - dga.Start > DgaWindow)
                {
                    dga = new DgaState(now);
                    _dga[clientIp] = dga;
                }
                dga.Domains.Add(baseDomain);
                if (dga.Domains.Count >= DgaDomains)
                {
                    (findings ??= []).Add(Base($"dga|{client.Key}", Dga, IdsSeverity.Warning, "Possible DGA lookups",
                        $"{client.Label} resolved {Plural(dga.Domains.Count, "random-looking domain")} within {DgaWindow.TotalMinutes:0} minutes, e.g. {string.Join(", ", dga.Domains.Take(3))}") with
                    { Metric = dga.Domains.Count });
                }
            }
        }

        return (IReadOnlyList<IdsFinding>?)findings ?? [];
    }

    /// <summary>Adds one subdomain to the client's window; null when the tracking table is full. Caller holds the lock.</summary>
    private (int Unique, double AvgLength)? TrackTunnel(string clientIp, string baseDomain, string sub, DateTime now)
    {
        var key = (clientIp, baseDomain);
        if (!_tunnel.TryGetValue(key, out var state) || now - state.Start > TunnelWindow)
        {
            if (state == null && _tunnel.Count >= MaxTrackedKeys) return null;
            state = new TunnelState(now);
            _tunnel[key] = state;
        }
        // Past this the verdict can't change within the window; stop growing the set
        if (state.Names.Count < MaxNamesPerWindow && state.Names.Add(sub)) state.TotalLength += sub.Length;
        return (state.Names.Count, (double)state.TotalLength / state.Names.Count);
    }

    /// <summary>Domains seen since the last call, with up to five clients each; clears the set.</summary>
    public IReadOnlyList<(string Domain, IReadOnlyCollection<string> Clients)> DrainRecentDomains()
    {
        lock (_lock)
        {
            var result = _recent.Select(kv => (kv.Key, (IReadOnlyCollection<string>)kv.Value.Clients)).ToList();
            _recent.Clear();
            return result;
        }
    }

    public void Prune(DateTime now)
    {
        lock (_lock)
        {
            foreach (var key in _tunnel.Where(kv => now - kv.Value.Start > TunnelWindow).Select(kv => kv.Key).ToList())
                _tunnel.Remove(key);
            foreach (var key in _dga.Where(kv => now - kv.Value.Start > DgaWindow).Select(kv => kv.Key).ToList())
                _dga.Remove(key);
        }
    }
}
