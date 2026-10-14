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
    private readonly DnsAnalyzer _dns;
    private readonly RouterLogAnalyzer _log;
    private readonly ArpAnalyzer _arp = new();

    public IdsService(
        IServiceScopeFactory scopeFactory,
        AlertService alertService,
        IHubContext<NetworkHub> hub,
        IThreatIntelLookup intel,
        ILogger<IdsService> logger)
    {
        this.scopeFactory = scopeFactory;
        this.alertService = alertService;
        this.hub = hub;
        this.intel = intel;
        this.logger = logger;
        _dns = new DnsAnalyzer(intel, ResolveIp);
        _log = new RouterLogAnalyzer(ResolveIp, user => _roster.ServiceAccounts.Contains(user));
    }

    public static readonly TimeSpan QuietPeriod = TimeSpan.FromMinutes(10);
    private static readonly TimeSpan FlushInterval = TimeSpan.FromSeconds(10);
    private static readonly TimeSpan RosterRefresh = TimeSpan.FromSeconds(60);
    private static readonly TimeSpan CategoryScanInterval = TimeSpan.FromMinutes(5);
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
    private volatile IReadOnlyList<IdsSuppression> _suppressions = [];
    private volatile Roster _roster = Roster.Empty;
    private volatile bool _loaded;
    private bool _capWarned;
    private DateTime _lastRosterRefresh = DateTime.MinValue;
    private DateTime _lastCategoryScan = DateTime.UtcNow;

    public ConnectionThresholds Thresholds { get; init; } = new();

    public IReadOnlyList<string> AddressListPatterns => _roster.AddressListPatterns;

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
        public int? Port;
        public DateTime FirstSeen, LastSeen, LastWritten;
        public int Hits;
        public double? Peak;
        public List<IdsEvidence> Evidence = [];
        public bool Dirty, Significant, Suppressed;
    }

    private sealed record Roster(
        Dictionary<string, (string? Mac, string Name)> ByIp,
        Dictionary<string, string> ByMac,
        HashSet<string> ServiceAccounts,
        HashSet<string> InfrastructureIps,
        IReadOnlyList<string> AddressListPatterns)
    {
        public static readonly Roster Empty = new(
            new(StringComparer.OrdinalIgnoreCase), new(StringComparer.OrdinalIgnoreCase),
            new(StringComparer.OrdinalIgnoreCase), new(StringComparer.OrdinalIgnoreCase),
            AddressListRules.DefaultPatterns);
    }

    // ── Client resolution ──

    public IdsClientRef ResolveIp(string ip)
    {
        var roster = _roster;
        if (roster.ByIp.TryGetValue(ip, out var hit))
            return new IdsClientRef(hit.Mac ?? ip, hit.Mac, hit.Name);
        return new IdsClientRef(ip, null, ip);
    }

    public IdsClientRef ResolveMac(string mac)
    {
        mac = mac.ToUpperInvariant();
        return new IdsClientRef(mac, mac, _roster.ByMac.TryGetValue(mac, out var name) ? name : mac);
    }

    /// <summary>Roster name for a MAC (or client key) and/or IP; null when the client is unknown.</summary>
    public string? ClientName(string? macOrKey, string? ip)
    {
        var roster = _roster;
        if (macOrKey != null && roster.ByMac.TryGetValue(macOrKey, out var byMac)) return byMac;
        if (macOrKey != null && roster.ByIp.TryGetValue(macOrKey, out var byKey)) return byKey.Name;
        return ip != null && roster.ByIp.TryGetValue(ip, out var byIp) ? byIp.Name : null;
    }

    private string LabelOf(ActiveConnectionDto c)
    {
        if (c.ClientName != null) return c.ClientName;
        var roster = _roster;
        if (c.ClientMac != null && roster.ByMac.TryGetValue(c.ClientMac.ToUpperInvariant(), out var byMac)) return byMac;
        return roster.ByIp.TryGetValue(c.ClientIp, out var byIp) ? byIp.Name : c.ClientIp;
    }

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
            now, LabelOf, intel, id => firstSeen.TryGetValue(id, out var t) ? t : null, Thresholds));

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
        Report(AddressListRules.Evaluate(deviceId, rows, _roster.AddressListPatterns, ResolveIp, now), now);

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
        foreach (var f in findings)
        {
            if (!f.Persist || IsSuppressed(f, now)) continue;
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
                Protocol = f.Protocol,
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
        Matches(s, f.RuleId, f.ClientKey, f.ClientIp, f.ClientMac, f.PeerIp, f.PeerDomain, f.Port, now);

    public static bool Matches(IdsSuppression s, string ruleId, string? clientKey, string? clientIp, string? clientMac,
        string? peerIp, string? peerDomain, int? port, DateTime now)
    {
        if (s.ExpiresAt is DateTime exp && exp <= now) return false;
        if (s.RuleId != null && s.RuleId != ruleId) return false;
        if (s.Client != null && !(SameText(s.Client, clientKey) || SameText(s.Client, clientIp) || SameText(s.Client, clientMac))) return false;
        if (s.Port != null && s.Port != port) return false;
        if (s.Peer != null && !(SameText(s.Peer, peerIp) || IsSameOrSubdomain(peerDomain, s.Peer))) return false;
        return s.RuleId != null || s.Client != null || s.Peer != null || s.Port != null;
    }

    private static bool SameText(string value, string? candidate) =>
        candidate != null && string.Equals(value, candidate, StringComparison.OrdinalIgnoreCase);

    private static bool IsSameOrSubdomain(string? domain, string parent) =>
        domain != null && domain.EndsWith(parent, StringComparison.OrdinalIgnoreCase)
        && (domain.Length == parent.Length || domain[^(parent.Length + 1)] == '.');

    private bool IsSuppressed(IdsFinding f, DateTime now)
    {
        var list = _suppressions;
        for (var i = 0; i < list.Count; i++)
            if (Matches(list[i], f, now)) return true;
        return false;
    }

    /// <summary>Reloads mutes and resolves open incidents that a new mute now covers.</summary>
    public async Task ReloadSuppressionsAsync(CancellationToken ct)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
        var now = DateTime.UtcNow;
        _suppressions = await db.IdsSuppressions.AsNoTracking().Where(s => s.ExpiresAt == null || s.ExpiresAt > now).ToListAsync(ct);
        lock (_lock)
        {
            foreach (var inc in _open.Values)
                inc.Suppressed = _suppressions.Any(s => Matches(s, inc.RuleId, inc.ClientKey, inc.ClientIp, inc.ClientMac, inc.PeerIp, inc.PeerDomain, inc.Port, now));
        }
    }

    // ── Background loop ──

    protected override async Task ExecuteAsync(CancellationToken stoppingToken)
    {
        await Task.Delay(TimeSpan.FromSeconds(5), stoppingToken);
        while (!stoppingToken.IsCancellationRequested)
        {
            try
            {
                if (!_loaded) await LoadOpenIncidentsAsync(stoppingToken);
                var now = DateTime.UtcNow;
                if (now - _lastRosterRefresh > RosterRefresh)
                {
                    await RefreshRosterAsync(stoppingToken);
                    await ReloadSuppressionsAsync(stoppingToken);
                    _lastRosterRefresh = now;
                    _dns.Prune(now);
                    _log.Prune(now);
                }
                if (now - _lastCategoryScan > CategoryScanInterval)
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
                    Protocol = i.Protocol,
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
        var clients = await db.Clients.AsNoTracking()
            .Select(c => new { c.MacAddress, c.IpAddress, c.Ipv6Address, c.DisplayName, c.Hostname })
            .ToListAsync(ct);
        var devices = await db.Devices.AsNoTracking().Select(d => new { d.Username, d.Host }).ToListAsync(ct);
        var patternsSetting = await db.AppSettings.AsNoTracking().Where(s => s.Key == "ids.addressLists").Select(s => s.Value).FirstOrDefaultAsync(ct);

        var byIp = new Dictionary<string, (string? Mac, string Name)>(StringComparer.OrdinalIgnoreCase);
        var byMac = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (var c in clients)
        {
            var mac = c.MacAddress.ToUpperInvariant();
            var name = c.DisplayName ?? c.Hostname ?? mac;
            byMac.TryAdd(mac, name);
            if (!string.IsNullOrEmpty(c.IpAddress)) byIp.TryAdd(c.IpAddress, (mac, name));
            if (c.Ipv6Address != null)
                foreach (var ip6 in c.Ipv6Address.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
                    byIp.TryAdd(ip6, (mac, name));
        }

        var patterns = string.IsNullOrWhiteSpace(patternsSetting)
            ? AddressListRules.DefaultPatterns
            : patternsSetting.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);

        _roster = new Roster(
            byIp,
            byMac,
            new HashSet<string>(devices.Select(d => d.Username).Where(u => !string.IsNullOrEmpty(u)), StringComparer.OrdinalIgnoreCase),
            new HashSet<string>(devices.Select(d => d.Host), StringComparer.OrdinalIgnoreCase),
            patterns);
    }

    /// <summary>
    /// Checks recently resolved domains against the Cloudflare category cache. Cache only: the
    /// classification API is queried by the DNS page, not once per DNS query.
    /// </summary>
    private async Task ScanDomainCategoriesAsync(CancellationToken ct)
    {
        var recent = _dns.DrainRecentDomains();
        if (recent.Count == 0) return;

        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
        var now = DateTime.UtcNow;
        foreach (var chunk in recent.Chunk(500))
        {
            var clientsByDomain = chunk.ToDictionary(r => r.Domain, r => r.Clients, StringComparer.OrdinalIgnoreCase);
            var names = clientsByDomain.Keys.ToList();
            var cached = await db.DomainCategoryCache.AsNoTracking()
                .Where(c => names.Contains(c.Domain))
                .Select(c => new { c.Domain, c.CategoriesJson })
                .ToListAsync(ct);
            foreach (var hit in cached)
            {
                var (severity, category) = RiskOf(hit.CategoriesJson);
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

    public static (IdsSeverity? Severity, string Category) RiskOf(string categoriesJson)
    {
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
                    _ when ContainsAny(name, "malware", "phishing", "command and control", "botnet", "spyware") => IdsSeverity.Critical,
                    _ when ContainsAny(name, "cryptomining", "dga", "spam", "unwanted") => IdsSeverity.Warning,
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
    }

    private static bool ContainsAny(string s, params string[] parts) =>
        parts.Any(p => s.Contains(p, StringComparison.OrdinalIgnoreCase));

    // ── Persistence ──

    private sealed record PendingWrite(OpenIncident Incident, IdsIncident Snapshot, bool Resolve, bool Escalated);

    private static readonly string[] UpdatedColumns =
    [
        nameof(IdsIncident.Severity), nameof(IdsIncident.Title), nameof(IdsIncident.Detail),
        nameof(IdsIncident.ClientKey), nameof(IdsIncident.ClientIp), nameof(IdsIncident.ClientMac),
        nameof(IdsIncident.PeerIp), nameof(IdsIncident.PeerDomain), nameof(IdsIncident.Port),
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
        Protocol = Clip(inc.Protocol, 10),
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
            $"Rule: {IdsRuleCatalog.Find(incident.RuleId)?.Title ?? incident.RuleId}",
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
