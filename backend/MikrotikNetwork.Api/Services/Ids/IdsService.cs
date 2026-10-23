using System.Text.Json;
using Microsoft.AspNetCore.SignalR;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services.Polling;

namespace MikrotikNetwork.Api.Services.Ids;

/// <summary>
/// The intrusion-detection hub. Sources (connection polls, DNS syslog, router log stream, ARP and
/// address-list snapshots) feed findings in; findings with the same key are folded into one
/// incident that stays open while it keeps firing and is resolved after <see cref="QuietPeriod"/>
/// without a hit. Incidents live in memory and are written to the database in batches, so the
/// 5-second connection poll never waits on a write.
/// </summary>
public sealed class IdsService : BackgroundService
{
    private readonly IServiceScopeFactory scopeFactory;
    private readonly AlertService alertService;
    private readonly IHubContext<NetworkHub> hub;
    private readonly IThreatIntelLookup intel;
    private readonly ILogger<IdsService> logger;
    private readonly IdsRuleStore _rules;
    private readonly ClientDirectory _clients;
    private readonly DnsAnalyzer _dns;
    private readonly RouterLogAnalyzer _log;
    private readonly ArpAnalyzer _arp;
    private readonly ModuleSettings? _modules;

    public IdsService(
        IServiceScopeFactory scopeFactory,
        AlertService alertService,
        IHubContext<NetworkHub> hub,
        IThreatIntelLookup intel,
        ILogger<IdsService> logger,
        IdsRuleStore? rules = null,
        ClientDirectory? clients = null,
        ModuleSettings? modules = null)
    {
        this.scopeFactory = scopeFactory;
        this.alertService = alertService;
        this.hub = hub;
        this.intel = intel;
        this.logger = logger;
        _modules = modules;
        _rules = rules ?? IdsRuleStore.Defaults();
        _clients = clients ?? new ClientDirectory(scopeFactory, Microsoft.Extensions.Logging.Abstractions.NullLogger<ClientDirectory>.Instance);
        _dns = new DnsAnalyzer(intel, ResolveIp, () => _rules.Current);
        _log = new RouterLogAnalyzer(ResolveIp, user => _roster.ServiceAccounts.Contains(user), () => _rules.Current);
        _arp = new ArpAnalyzer(() => _rules.Current);
    }

    public static readonly TimeSpan QuietPeriod = TimeSpan.FromMinutes(10);
    private static readonly TimeSpan FlushInterval = TimeSpan.FromSeconds(10);
    private static readonly TimeSpan RosterRefresh = TimeSpan.FromSeconds(60);
    private static readonly TimeSpan LiveMaxAge = TimeSpan.FromSeconds(30);
    // Only hit count / last-seen changed: no need to write more often than this
    private static readonly TimeSpan RefreshWriteInterval = TimeSpan.FromSeconds(60);
    private const int MaxEvidence = 50;
    private const int MaxOpenIncidents = 5000;

    private static readonly JsonSerializerOptions JsonOpts = new(JsonSerializerDefaults.Web);

    private readonly Lock _lock = new();
    // Flushes and purges touch the incident table in sequence, never interleaved
    private readonly SemaphoreSlim _writeGate = new(1, 1);
    private readonly Dictionary<string, OpenIncident> _open = new(StringComparer.Ordinal);
    private readonly Dictionary<Guid, (DateTime At, IReadOnlyList<IdsFinding> Findings)> _live = [];
    private readonly Dictionary<Guid, Dictionary<string, DateTime>> _flowFirstSeen = [];
    private volatile IReadOnlyList<IdsMute> _suppressions = [];
    private volatile Roster _roster = Roster.Empty;
    private volatile bool _loaded;
    private bool _capWarned;
    private DateTime _lastRosterRefresh = DateTime.MinValue;
    private DateTime _lastCategoryScan = DateTime.UtcNow;

    /// <summary>Patterns saved in Settings, else the address-list rule's defaults from the rules file.</summary>
    public IReadOnlyList<string> AddressListPatterns =>
        _roster.AddressListPatterns ?? _rules.Current.Params(IdsRuleCatalog.AddressList).Strings("patterns");

    private sealed class OpenIncident
    {
        public long DbId;
        public required string Key;
        public required string RuleId;
        public IdsSeverity Severity;
        public IdsSeverity NotifiedSeverity;
        public string Title = "";
        public string Detail = "";
        public Guid? DeviceId;
        public string? ClientKey, ClientIp, ClientMac, PeerIp, PeerDomain, Protocol;
        public int? Port, SourcePort;
        public bool? Inbound;
        public DateTime FirstSeen, LastSeen, LastWritten;
        public int Hits;
        public double? Peak;
        public List<IdsEvidence> Evidence = [];
        public bool Dirty, Significant, Suppressed;
    }

    private sealed record Roster(
        HashSet<string> ServiceAccounts,
        HashSet<string> InfrastructureIps,
        IReadOnlyList<string>? AddressListPatterns)
    {
        public static readonly Roster Empty = new(
            new(StringComparer.OrdinalIgnoreCase), new(StringComparer.OrdinalIgnoreCase), null);
    }

    // ── Client resolution (shared ClientDirectory, refreshed every loop tick) ──

    public IdsClientRef ResolveIp(string ip) =>
        _clients.Current.FindIp(ip) is { } c ? new IdsClientRef(c.Mac, c.Mac, c.Name) : new IdsClientRef(ip, null, ip);

    public IdsClientRef ResolveMac(string mac)
    {
        mac = mac.ToUpperInvariant();
        return new IdsClientRef(mac, mac, _clients.Current.FindMac(mac)?.Name ?? mac);
    }

    /// <summary>Client name for a MAC (or client key) and/or IP; null when the client is unknown.</summary>
    public string? ClientName(string? macOrKey, string? ip) => _clients.Current.Resolve(macOrKey, ip)?.Name;

    private string LabelOf(ActiveConnectionDto c) =>
        c.ClientName ?? _clients.Current.Resolve(c.ClientMac, c.ClientIp)?.Name ?? c.ClientIp;

    // ── Sources ──

    /// <summary>
    /// Runs the connection rules over one router's full (uncapped) connection table and returns
    /// the flagged flow ids, so the caller can keep them in the published snapshot.
    /// </summary>
    public IReadOnlySet<string> EvaluateConnections(Guid deviceId, IReadOnlyList<ActiveConnectionDto> rows, DateTime now)
    {
        Dictionary<string, DateTime> firstSeen;
        lock (_lock)
        {
            if (!_flowFirstSeen.TryGetValue(deviceId, out var previous)) previous = [];
            firstSeen = new Dictionary<string, DateTime>(rows.Count);
            foreach (var c in rows)
                firstSeen[c.Id] = previous.TryGetValue(c.Id, out var seen) ? seen : now;
            _flowFirstSeen[deviceId] = firstSeen;
        }

        var findings = ConnectionRules.Evaluate(rows, new ConnectionRuleContext(
            now, LabelOf, intel, id => firstSeen.TryGetValue(id, out var t) ? t : null, _rules.Current));

        lock (_lock) _live[deviceId] = (now, findings);

        var flagged = new HashSet<string>(StringComparer.Ordinal);
        foreach (var f in findings)
        {
            if (IsSuppressed(f, now)) continue;
            flagged.UnionWith(f.FlowIds);
            if (f.Persist)
                lock (_lock) Fold(f, now);
        }
        return flagged;
    }

    public void ObserveDnsQuery(string clientIp, string domain, string queryType)
    {
        try
        {
            var now = DateTime.UtcNow;
            Report(_dns.Observe(clientIp, domain, queryType, now), now);
        }
        catch (Exception ex)
        {
            logger.LogDebug(ex, "IDS DNS analysis failed for {Domain}", domain);
        }
    }

    public void ObserveRouterLog(RouterLogEntry entry)
    {
        try
        {
            Report(_log.Observe(entry), entry.Timestamp == default ? DateTime.UtcNow : entry.Timestamp);
        }
        catch (Exception ex)
        {
            logger.LogDebug(ex, "IDS log analysis failed");
        }
    }

    public void ObserveArp(Guid deviceId, IReadOnlyList<PolledArpEntry> entries, DateTime now) =>
        Report(_arp.Observe(deviceId, entries, _roster.InfrastructureIps, ResolveMac, now), now);

    public void ObserveAddressLists(Guid deviceId, IReadOnlyList<Dictionary<string, string>> rows, DateTime now) =>
        Report(AddressListRules.Evaluate(deviceId, rows, AddressListPatterns, ResolveIp, now), now);

    public void ObserveRouterConfig(Guid deviceId, string deviceName,
        IReadOnlyDictionary<string, IReadOnlyList<Dictionary<string, string>>> tables, DateTime now) =>
        Report(RouterHardeningRules.Evaluate(deviceId, deviceName, tables,
            _rules.Current.Params(IdsRuleCatalog.RouterHardening).Set("ignoreChecks"), now), now);

    public void ForgetDevice(Guid deviceId)
    {
        lock (_lock)
        {
            _live.Remove(deviceId);
            _flowFirstSeen.Remove(deviceId);
        }
        _arp.Forget(deviceId);
    }

    // ── Live view (Connections page) ──

    public sealed record LiveFinding(IdsFinding Finding, long? IncidentId);

    public IReadOnlyList<LiveFinding> GetLiveFindings()
    {
        var now = DateTime.UtcNow;
        var result = new List<LiveFinding>();
        lock (_lock)
        {
            foreach (var (_, (at, findings)) in _live)
            {
                if (now - at > LiveMaxAge) continue;
                foreach (var f in findings)
                {
                    if (IsSuppressed(f, now)) continue;
                    long? incidentId = _open.TryGetValue(f.Key, out var inc) && inc.DbId > 0 ? inc.DbId : null;
                    result.Add(new LiveFinding(f, incidentId));
                }
            }
        }
        return result;
    }

    public IReadOnlySet<string> GetLiveFlowIds() =>
        GetLiveFindings().SelectMany(f => f.Finding.FlowIds).ToHashSet(StringComparer.Ordinal);

    // ── Incident folding ──

    public void Report(IEnumerable<IdsFinding> findings, DateTime now)
    {
        var rules = _rules.Current;
        foreach (var f in findings)
        {
            if (!f.Persist || !rules.IsEnabled(f.RuleId) || IsSuppressed(f, now)) continue;
            lock (_lock) Fold(f, now);
        }
    }

    private void Fold(IdsFinding f, DateTime now)
    {
        if (!_open.TryGetValue(f.Key, out var inc))
        {
            if (_open.Count >= MaxOpenIncidents)
            {
                if (!_capWarned)
                {
                    _capWarned = true;
                    logger.LogWarning("IDS has {Max} open incidents; new ones are dropped until some resolve", MaxOpenIncidents);
                }
                return;
            }
            inc = new OpenIncident
            {
                Key = f.Key,
                RuleId = f.RuleId,
                Severity = f.Severity,
                Title = f.Title,
                Detail = f.Detail,
                DeviceId = f.DeviceId,
                ClientKey = f.ClientKey,
                ClientIp = f.ClientIp,
                ClientMac = f.ClientMac,
                PeerIp = f.PeerIp,
                PeerDomain = f.PeerDomain,
                Port = f.Port,
                SourcePort = f.SourcePort,
                Protocol = f.Protocol,
                Inbound = f.Inbound,
                FirstSeen = now,
                LastSeen = now,
                Hits = 1,
                Peak = f.Metric,
                Evidence = [.. f.Evidence.TakeLast(MaxEvidence)],
                Dirty = true,
                Significant = true,
            };
            _open[f.Key] = inc;
            return;
        }

        inc.LastSeen = now > inc.LastSeen ? now : inc.LastSeen;
        inc.Hits++;
        inc.Dirty = true;
        if (f.Severity > inc.Severity)
        {
            inc.Severity = f.Severity;
            inc.Significant = true;
        }
        // The description follows the worst state seen, so "brute force" is not overwritten by a later single failure
        if (f.Severity >= inc.Severity && (f.Title != inc.Title || f.Detail != inc.Detail))
        {
            inc.Title = f.Title;
            inc.Detail = f.Detail;
        }
        inc.ClientKey ??= f.ClientKey;
        inc.ClientIp ??= f.ClientIp;
        inc.ClientMac ??= f.ClientMac;
        inc.PeerIp ??= f.PeerIp;
        inc.PeerDomain ??= f.PeerDomain;
        inc.Port ??= f.Port;
        inc.SourcePort ??= f.SourcePort;
        inc.Inbound ??= f.Inbound;
        inc.DeviceId ??= f.DeviceId;

        var isPeak = f.Metric is double m && (inc.Peak is null || m > inc.Peak);
        if (isPeak)
        {
            inc.Peak = f.Metric;
            inc.Significant = true;
        }
        if (f.AppendEvidence)
        {
            inc.Evidence.AddRange(f.Evidence);
            if (inc.Evidence.Count > MaxEvidence) inc.Evidence.RemoveRange(0, inc.Evidence.Count - MaxEvidence);
            inc.Significant = true;
        }
        else if (isPeak || inc.Evidence.Count == 0)
        {
            inc.Evidence = [.. f.Evidence.Take(MaxEvidence)];
        }
    }

    // ── Suppressions ──

    public static bool Matches(IdsSuppression s, IdsFinding f, DateTime now) =>
        IdsMute.Compile(s).Matches(IdsMuteTarget.Of(f), now);

    private static IdsMuteTarget TargetOf(OpenIncident inc) =>
        new(inc.RuleId, inc.Severity, inc.ClientKey, inc.ClientIp, inc.ClientMac, inc.PeerIp, inc.PeerDomain,
            inc.Port, inc.SourcePort, inc.Protocol, inc.Inbound);

    private bool IsSuppressed(IdsFinding f, DateTime now)
    {
        var list = _suppressions;
        if (list.Count == 0) return false;
        var target = IdsMuteTarget.Of(f);
        for (var i = 0; i < list.Count; i++)
            if (list[i].Matches(target, now)) return true;
        return false;
    }

    /// <summary>Reloads mutes and resolves open incidents that a new mute now covers.</summary>
    public async Task ReloadSuppressionsAsync(CancellationToken ct)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
        var now = DateTime.UtcNow;
        var rows = await db.IdsSuppressions.AsNoTracking().Where(s => s.Enabled && (s.ExpiresAt == null || s.ExpiresAt > now)).ToListAsync(ct);
        _suppressions = [.. rows.Select(IdsMute.Compile)];
        var rules = _rules.Current;
        lock (_lock)
        {
            foreach (var inc in _open.Values)
            {
                var target = TargetOf(inc);
                inc.Suppressed = !rules.IsEnabled(inc.RuleId) || _suppressions.Any(s => s.Matches(target, now));
            }
        }
    }

    /// <summary>A rule switched off in the rules file stops its open incidents at the next flush, like a mute.</summary>
    private void ResolveDisabledRules()
    {
        var rules = _rules.Current;
        lock (_lock)
            foreach (var inc in _open.Values)
                if (!rules.IsEnabled(inc.RuleId)) inc.Suppressed = true;
    }

    // ── Background loop ──

    protected override async Task ExecuteAsync(CancellationToken stoppingToken)
    {
        await Task.Delay(TimeSpan.FromSeconds(5), stoppingToken);
        while (!stoppingToken.IsCancellationRequested)
        {
            try
            {
                if (_modules != null && !(await _modules.GetAsync(stoppingToken)).Security)
                {
                    // Nothing new is reported; still let incidents that were open go quiet and resolve
                    if (_loaded) await FlushAsync(stoppingToken);
                    await Task.Delay(FlushInterval, stoppingToken);
                    continue;
                }
                if (!_loaded) await LoadOpenIncidentsAsync(stoppingToken);
                if (_rules.ReloadIfChanged()) ResolveDisabledRules();
                await _clients.GetAsync(stoppingToken);
                var now = DateTime.UtcNow;
                if (now - _lastRosterRefresh > RosterRefresh)
                {
                    await RefreshRosterAsync(stoppingToken);
                    await ReloadSuppressionsAsync(stoppingToken);
                    _lastRosterRefresh = now;
                    _dns.Prune(now);
                    _log.Prune(now);
                }
                if (now - _lastCategoryScan > _rules.Current.Params(IdsRuleCatalog.DnsCategory).Minutes("scanIntervalMinutes", 5))
                {
                    _lastCategoryScan = now;
                    await ScanDomainCategoriesAsync(stoppingToken);
                }
                await FlushAsync(stoppingToken);
            }
            catch (Exception ex) when (ex is not OperationCanceledException)
            {
                logger.LogWarning(ex, "IDS flush failed");
            }
            await Task.Delay(FlushInterval, stoppingToken);
        }
    }

    public override async Task StopAsync(CancellationToken cancellationToken)
    {
        await base.StopAsync(cancellationToken);
        try { await FlushAsync(cancellationToken); }
        catch (Exception ex) { logger.LogDebug(ex, "Final IDS flush failed"); }
    }

    private async Task LoadOpenIncidentsAsync(CancellationToken ct)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
        var open = await db.IdsIncidents.AsNoTracking().Where(i => i.ResolvedAt == null).ToListAsync(ct);
        lock (_lock)
        {
            foreach (var i in open)
            {
                // Should a duplicate open key exist (crash between writes), the newest wins and the rest resolve
                if (_open.TryGetValue(i.Key, out var existing) && existing.DbId > i.Id) continue;
                _open[i.Key] = new OpenIncident
                {
                    DbId = i.Id,
                    Key = i.Key,
                    RuleId = i.RuleId,
                    Severity = i.Severity,
                    NotifiedSeverity = i.Severity,
                    Title = i.Title,
                    Detail = i.Detail,
                    DeviceId = i.DeviceId,
                    ClientKey = i.ClientKey,
                    ClientIp = i.ClientIp,
                    ClientMac = i.ClientMac,
                    PeerIp = i.PeerIp,
                    PeerDomain = i.PeerDomain,
                    Port = i.Port,
                    SourcePort = i.SourcePort,
                    Protocol = i.Protocol,
                    Inbound = i.Inbound,
                    FirstSeen = i.FirstSeenAt,
                    LastSeen = i.LastSeenAt,
                    LastWritten = i.LastSeenAt,
                    Hits = i.HitCount,
                    Peak = i.PeakMetric,
                    Evidence = DeserializeEvidence(i.EvidenceJson),
                };
            }
        }
        var stale = open.Where(i => !_open.TryGetValue(i.Key, out var kept) || kept.DbId != i.Id).Select(i => i.Id).ToList();
        if (stale.Count > 0)
            await db.IdsIncidents.Where(i => stale.Contains(i.Id)).ExecuteUpdateAsync(u => u.SetProperty(i => i.ResolvedAt, i => i.LastSeenAt), ct);
        _loaded = true;
    }

    private async Task RefreshRosterAsync(CancellationToken ct)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
        var devices = await db.Devices.AsNoTracking().Select(d => new { d.Username, d.Host }).ToListAsync(ct);
        var patternsSetting = await db.AppSettings.AsNoTracking().Where(s => s.Key == "ids.addressLists").Select(s => s.Value).FirstOrDefaultAsync(ct);

        IReadOnlyList<string>? patterns = string.IsNullOrWhiteSpace(patternsSetting)
            ? null
            : patternsSetting.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);

        _roster = new Roster(
            new HashSet<string>(devices.Select(d => d.Username).Where(u => !string.IsNullOrEmpty(u)), StringComparer.OrdinalIgnoreCase),
            new HashSet<string>(devices.Select(d => d.Host), StringComparer.OrdinalIgnoreCase),
            patterns);
    }

    /// <summary>
    /// Checks recently resolved domains against the Cloudflare category cache. Domains never seen
    /// before are looked up first, a limited number per scan (fetchPerScan) so a busy network
    /// cannot exhaust the API quota; the rest follow on later scans as they are queried again.
    /// </summary>
    private async Task ScanDomainCategoriesAsync(CancellationToken ct)
    {
        var recent = _dns.DrainRecentDomains();
        if (recent.Count == 0) return;

        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
        var now = DateTime.UtcNow;
        var categoryParams = _rules.Current.Params(IdsRuleCatalog.DnsCategory);

        var budget = categoryParams.Int("fetchPerScan", 40);
        var intelService = scope.ServiceProvider.GetService<CloudflareDomainIntelService>();
        if (budget > 0 && intelService != null && await db.CloudflareConfigs.AnyAsync(c => c.Enabled, ct))
        {
            try
            {
                // Most-queried first: those are the lookups that matter if one turns out malicious.
                // Local zones never reach Cloudflare: the configured list, plus the zones the LAN's
                // own hostnames live in (pve01.home.example → *.home.example).
                var localSuffixes = categoryParams.Strings("ignoreSuffixes")
                    .Concat((await _clients.GetAsync(ct)).Addresses
                        .Select(a => a.Value.Name)
                        .Where(n => n.IndexOf('.') is > 0 and var i && i < n.Length - 1)
                        .Select(n => n[n.IndexOf('.')..].ToLowerInvariant()))
                    .ToHashSet(StringComparer.OrdinalIgnoreCase);
                var candidates = recent
                    .OrderByDescending(r => r.Clients.Count)
                    .Select(r => r.Domain)
                    .Where(d => !localSuffixes.Any(sfx => d.EndsWith(sfx, StringComparison.OrdinalIgnoreCase)));
                var unknown = await intelService.UncachedAsync(candidates, ct);
                if (unknown.Count > 0)
                    await intelService.GetBulkCategoriesAsync(unknown, maxFetch: budget, ct);
            }
            catch (Exception ex) when (ex is not OperationCanceledException)
            {
                logger.LogDebug(ex, "Cloudflare prefetch for the dns-category rule failed");
            }
        }

        foreach (var chunk in recent.Chunk(500))
        {
            var clientsByDomain = chunk.ToDictionary(r => r.Domain, r => r.Clients, StringComparer.OrdinalIgnoreCase);
            var names = clientsByDomain.Keys.ToList();
            var cached = await db.DomainCategoryCache.AsNoTracking()
                .Where(c => names.Contains(c.Domain))
                .Select(c => new { c.Domain, c.CategoriesJson, c.RiskTypesJson })
                .ToListAsync(ct);
            foreach (var hit in cached)
            {
                // Security verdicts (risk types) first: content categories rarely say "malware"
                var (severity, category) = Worst(RiskOf(hit.RiskTypesJson, categoryParams), RiskOf(hit.CategoriesJson, categoryParams));
                if (severity == null || !clientsByDomain.TryGetValue(hit.Domain, out var clients)) continue;
                foreach (var clientIp in clients)
                {
                    var client = ResolveIp(clientIp);
                    Report([new IdsFinding($"dns-cat|{client.Key}|{hit.Domain}", IdsRuleCatalog.DnsCategory, severity.Value,
                        $"{category} domain lookup", $"{client.Label} looked up {hit.Domain}, categorised as {category} by Cloudflare")
                    {
                        ClientKey = client.Key,
                        ClientIp = clientIp,
                        ClientMac = client.Mac,
                        PeerDomain = hit.Domain,
                        Evidence = [new IdsEvidence(now, ClientIp: clientIp, Domain: hit.Domain, Note: category)],
                    }], now);
                }
            }
        }
    }

    /// <summary>Worst Cloudflare category by the dns-category rule's keyword lists.</summary>
    public static (IdsSeverity? Severity, string Category) RiskOf(string categoriesJson, IdsRuleParams? p = null)
    {
        p ??= IdsRuleSet.Default.Params(IdsRuleCatalog.DnsCategory);
        var critical = p.Strings("critical");
        var warning = p.Strings("warning");
        try
        {
            using var doc = JsonDocument.Parse(categoriesJson);
            IdsSeverity? worst = null;
            var label = "";
            foreach (var el in doc.RootElement.EnumerateArray())
            {
                if (!el.TryGetProperty("name", out var nameEl) || nameEl.GetString() is not { } name) continue;
                IdsSeverity? sev = name switch
                {
                    _ when ContainsAny(name, critical) => IdsSeverity.Critical,
                    _ when ContainsAny(name, warning) => IdsSeverity.Warning,
                    _ => null,
                };
                if (sev != null && (worst == null || sev > worst))
                {
                    worst = sev;
                    label = name;
                }
            }
            return (worst, label);
        }
        catch (JsonException)
        {
            return (null, "");
        }
        catch (InvalidOperationException)
        {
            return (null, ""); // not an array
        }
    }

    private static (IdsSeverity? Severity, string Category) Worst((IdsSeverity? Severity, string Category) a, (IdsSeverity? Severity, string Category) b) =>
        a.Severity == null ? b : b.Severity > a.Severity ? b : a;

    private static bool ContainsAny(string s, IReadOnlyList<string> parts) =>
        parts.Any(p => s.Contains(p, StringComparison.OrdinalIgnoreCase));

    // ── Persistence ──

    private sealed record PendingWrite(OpenIncident Incident, IdsIncident Snapshot, bool Resolve, bool Escalated);

    private static readonly string[] UpdatedColumns =
    [
        nameof(IdsIncident.Severity), nameof(IdsIncident.Title), nameof(IdsIncident.Detail),
        nameof(IdsIncident.ClientKey), nameof(IdsIncident.ClientIp), nameof(IdsIncident.ClientMac),
        nameof(IdsIncident.PeerIp), nameof(IdsIncident.PeerDomain), nameof(IdsIncident.Port),
        nameof(IdsIncident.SourcePort), nameof(IdsIncident.Inbound),
        nameof(IdsIncident.LastSeenAt), nameof(IdsIncident.HitCount), nameof(IdsIncident.PeakMetric),
        nameof(IdsIncident.EvidenceJson), nameof(IdsIncident.ResolvedAt),
    ];

    public async Task FlushAsync(CancellationToken ct)
    {
        await _writeGate.WaitAsync(ct);
        try { await FlushCoreAsync(ct); }
        finally { _writeGate.Release(); }
    }

    /// <summary>
    /// Deletes recorded incidents. A full purge also drops the open ones held in memory, so anything
    /// still happening is recorded again as a fresh incident on its next hit.
    /// </summary>
    public async Task<int> PurgeIncidentsAsync(bool resolvedOnly, CancellationToken ct)
    {
        await _writeGate.WaitAsync(ct);
        try
        {
            using var scope = scopeFactory.CreateScope();
            var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
            if (resolvedOnly)
                return await db.IdsIncidents.Where(i => i.ResolvedAt != null).ExecuteDeleteAsync(ct);

            lock (_lock)
            {
                _open.Clear();
                _capWarned = false;
            }
            return await db.IdsIncidents.ExecuteDeleteAsync(ct);
        }
        finally
        {
            _writeGate.Release();
        }
    }

    private async Task FlushCoreAsync(CancellationToken ct)
    {
        var now = DateTime.UtcNow;
        var inserts = new List<PendingWrite>();
        var updates = new List<PendingWrite>();
        lock (_lock)
        {
            foreach (var inc in _open.Values.ToList())
            {
                var resolve = inc.Suppressed || now - inc.LastSeen > QuietPeriod;
                if (resolve) _open.Remove(inc.Key);

                List<PendingWrite> target;
                if (inc.DbId == 0)
                {
                    // Muted before it was ever written: nothing to record
                    if (inc.Suppressed) continue;
                    target = inserts;
                }
                else if (resolve || inc.Significant || (inc.Dirty && now - inc.LastWritten > RefreshWriteInterval))
                {
                    target = updates;
                }
                else continue;

                // Snapshot only what gets written — it serializes the evidence
                target.Add(new PendingWrite(inc, Snapshot(inc, resolve), resolve, inc.Severity > inc.NotifiedSeverity));
                inc.Dirty = false;
                inc.Significant = false;
                inc.LastWritten = now;
                inc.NotifiedSeverity = inc.Severity;
            }
        }
        if (inserts.Count == 0 && updates.Count == 0) return;

        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();

        if (inserts.Count > 0)
        {
            db.IdsIncidents.AddRange(inserts.Select(w => w.Snapshot));
            try
            {
                await db.SaveChangesAsync(ct);
            }
            catch (Exception)
            {
                // Put them back so the next flush retries instead of losing the incidents
                lock (_lock)
                    foreach (var w in inserts)
                        if (!w.Resolve) _open.TryAdd(w.Incident.Key, w.Incident);
                throw;
            }
            lock (_lock)
                foreach (var w in inserts)
                    w.Incident.DbId = w.Snapshot.Id;
        }

        if (updates.Count > 0)
        {
            // Attach-and-mark instead of read-then-modify: one round trip, and the acknowledgement
            // columns (owned by the controller) are never written from here.
            db.ChangeTracker.Clear();
            foreach (var w in updates)
            {
                var entry = db.IdsIncidents.Attach(w.Snapshot);
                foreach (var p in UpdatedColumns) entry.Property(p).IsModified = true;
            }
            try
            {
                await db.SaveChangesAsync(ct);
            }
            catch (DbUpdateConcurrencyException ex)
            {
                logger.LogDebug(ex, "IDS incident vanished before its update");
            }
        }

        foreach (var w in inserts)
            await NotifyAsync(w.Snapshot, isNew: true);
        foreach (var w in updates.Where(u => u.Escalated && !u.Resolve))
            await NotifyAsync(w.Snapshot, isNew: false);
    }

    private static IdsIncident Snapshot(OpenIncident inc, bool resolve) => new()
    {
        Id = inc.DbId,
        Key = IdsText.Truncate(inc.Key, 300),
        RuleId = inc.RuleId,
        Severity = inc.Severity,
        Title = IdsText.Truncate(inc.Title, 200),
        Detail = IdsText.Truncate(inc.Detail, 1000),
        DeviceId = inc.DeviceId,
        ClientKey = Clip(inc.ClientKey, 45),
        ClientIp = Clip(inc.ClientIp, 45),
        ClientMac = Clip(inc.ClientMac, 17),
        PeerIp = Clip(inc.PeerIp, 45),
        PeerDomain = Clip(inc.PeerDomain, 255),
        Port = inc.Port,
        SourcePort = inc.SourcePort,
        Protocol = Clip(inc.Protocol, 10),
        Inbound = inc.Inbound,
        FirstSeenAt = inc.FirstSeen,
        LastSeenAt = inc.LastSeen,
        ResolvedAt = resolve ? inc.LastSeen : null,
        HitCount = inc.Hits,
        PeakMetric = inc.Peak,
        EvidenceJson = inc.Evidence.Count == 0 ? null : JsonSerializer.Serialize(inc.Evidence, JsonOpts),
    };

    private static string? Clip(string? s, int max) => s == null || s.Length <= max ? s : s[..max];

    public static List<IdsEvidence> DeserializeEvidence(string? json)
    {
        if (string.IsNullOrEmpty(json)) return [];
        try { return JsonSerializer.Deserialize<List<IdsEvidence>>(json, JsonOpts) ?? []; }
        catch (JsonException) { return []; }
    }

    private async Task NotifyAsync(IdsIncident incident, bool isNew)
    {
        var client = incident.ClientIp ?? incident.ClientKey;
        var details = string.Join('\n', new[]
        {
            $"Severity: {incident.Severity}",
            $"Rule: {_rules.Current.Find(incident.RuleId)?.Title ?? incident.RuleId}",
            client != null ? $"Client: {client}" : null,
            incident.PeerIp != null || incident.PeerDomain != null ? $"Peer: {incident.PeerDomain ?? incident.PeerIp}{(incident.Port != null ? $":{incident.Port}" : "")}" : null,
            $"First seen: {incident.FirstSeenAt:u}",
        }.Where(l => l != null));

        alertService.Enqueue(AlertEventType.IdsIncident, incident.Detail, incident.Key, details,
            title: $"{(isNew ? "" : "Escalated: ")}{incident.Title}", level: (int)incident.Severity);

        try
        {
            await hub.Clients.Group("network").SendAsync("IdsIncident", new
            {
                id = incident.Id,
                severity = incident.Severity.ToString().ToLowerInvariant(),
                title = incident.Title,
                detail = incident.Detail,
                timestamp = DateTime.UtcNow,
            });
        }
        catch (Exception ex)
        {
            logger.LogDebug(ex, "IDS SignalR push failed");
        }
    }
}
