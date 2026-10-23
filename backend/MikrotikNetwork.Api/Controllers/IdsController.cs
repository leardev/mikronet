using System.Security.Claims;
using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.AspNetCore.SignalR;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;
using MikrotikNetwork.Api.Services.Ids;

namespace MikrotikNetwork.Api.Controllers;

/// <summary>
/// Intrusion detection: recorded incidents (what happened when), the live findings behind the
/// Connections page, mutes, and the threat-intel feeds the rules match against.
/// </summary>
[ApiController]
[Route("api/v1/[controller]")]
[Authorize(Policy = AuthConstants.ViewerPolicy)]
public class IdsController(
    AppDbContext db,
    IdsService ids,
    IdsRuleStore ruleStore,
    ClientDirectory clientDirectory,
    ThreatIntelService threatIntel,
    CredentialProtectionService credentials,
    IHubContext<NetworkHub> hub) : ControllerBase
{
    private const int MaxHours = 24 * 3650;

    // ── Incidents ──

    /// <summary>Incidents active at any point in the last <paramref name="hours"/>, newest first.</summary>
    /// <param name="severity">Minimum severity: info, warning or critical.</param>
    /// <param name="rule">Comma-separated rule ids.</param>
    /// <param name="client">Client MAC or IP.</param>
    /// <param name="status">open, resolved or all.</param>
    [HttpGet("incidents")]
    public async Task<ActionResult<IdsIncidentPageDto>> GetIncidents(
        [FromQuery] int hours = 24,
        [FromQuery] string? severity = null,
        [FromQuery] string? rule = null,
        [FromQuery] string? client = null,
        [FromQuery] string status = "all",
        [FromQuery] bool unacknowledged = false,
        [FromQuery] string? search = null,
        [FromQuery] int page = 1,
        [FromQuery] int pageSize = 50,
        CancellationToken ct = default)
    {
        page = Math.Max(1, page);
        pageSize = Math.Clamp(pageSize, 1, 200);
        var query = Filter(db.IdsIncidents.AsNoTracking(), hours, severity, rule, client, status, unacknowledged, search);

        var total = await query.CountAsync(ct);
        var rows = await query
            .OrderByDescending(i => i.FirstSeenAt)
            .ThenByDescending(i => i.Id)
            .Skip((page - 1) * pageSize)
            .Take(pageSize)
            .ToListAsync(ct);

        var names = await clientDirectory.GetAsync(ct);
        return Ok(new IdsIncidentPageDto([.. rows.Select(r => ToDto(r, names))], total, page, pageSize));
    }

    [HttpGet("incidents/{id:long}")]
    public async Task<ActionResult<IdsIncidentDetailDto>> GetIncident(long id, CancellationToken ct)
    {
        var row = await db.IdsIncidents.AsNoTracking().FirstOrDefaultAsync(i => i.Id == id, ct);
        if (row is null) return NotFound();
        var names = await clientDirectory.GetAsync(ct);
        var evidence = IdsService.DeserializeEvidence(row.EvidenceJson)
            .Select(e => new IdsEvidenceDto(e.Time, e.ClientIp, e.PeerIp, e.Port, e.Protocol, e.Domain, e.Application,
                e.TxBytes, e.RxBytes, e.Connections, e.State, e.Country, e.Note))
            .ToList();
        return Ok(new IdsIncidentDetailDto(ToDto(row, names), evidence));
    }

    [HttpPost("incidents/{id:long}/acknowledge")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<ActionResult<IdsIncidentDto>> Acknowledge(long id)
    {
        var row = await db.IdsIncidents.FirstOrDefaultAsync(i => i.Id == id);
        if (row is null) return NotFound();
        row.AcknowledgedAt ??= DateTime.UtcNow;
        row.AcknowledgedBy ??= CurrentUser();
        await AuditHelper.LogAsync(db, hub, HttpContext, "Acknowledge", "IdsIncident", id.ToString(), row.Title);
        await db.SaveChangesAsync();
        return Ok(ToDto(row, await clientDirectory.GetAsync()));
    }

    /// <summary>Acknowledges every unacknowledged incident matching the same filters as the list.</summary>
    [HttpPost("incidents/acknowledge")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<ActionResult<int>> AcknowledgeMatching(
        [FromQuery] int hours = 24,
        [FromQuery] string? severity = null,
        [FromQuery] string? rule = null,
        [FromQuery] string? client = null,
        [FromQuery] string status = "all",
        [FromQuery] string? search = null)
    {
        var now = DateTime.UtcNow;
        var user = CurrentUser();
        var count = await Filter(db.IdsIncidents, hours, severity, rule, client, status, unacknowledged: true, search)
            .ExecuteUpdateAsync(u => u
                .SetProperty(i => i.AcknowledgedAt, now)
                .SetProperty(i => i.AcknowledgedBy, user));
        await AuditHelper.LogAsync(db, hub, HttpContext, "Acknowledge", "IdsIncident", null, $"Acknowledged {count} incidents");
        await db.SaveChangesAsync();
        return Ok(count);
    }

    /// <summary>Deletes recorded incidents; mutes and feed settings are kept.</summary>
    /// <param name="resolvedOnly">Keep incidents that are still active.</param>
    [HttpDelete("incidents")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<ActionResult<int>> PurgeIncidents([FromQuery] bool resolvedOnly = false)
    {
        var count = await ids.PurgeIncidentsAsync(resolvedOnly, CancellationToken.None);
        await AuditHelper.LogAsync(db, hub, HttpContext, "Purge", "IdsIncident", null,
            $"Purged {count} {(resolvedOnly ? "resolved " : "")}security incidents");
        await db.SaveChangesAsync();
        return Ok(count);
    }

    [HttpGet("summary")]
    public async Task<ActionResult<IdsSummaryDto>> GetSummary([FromQuery] int hours = 24, CancellationToken ct = default)
    {
        hours = Math.Clamp(hours, 1, MaxHours);
        var now = DateTime.UtcNow;
        var since = now.AddHours(-hours);

        var open = await db.IdsIncidents.AsNoTracking()
            .Where(i => i.ResolvedAt == null)
            .GroupBy(i => i.Severity)
            .Select(g => new { Severity = g.Key, Count = g.Count() })
            .ToListAsync(ct);

        // Aggregated in SQL: a logged WAN drop rule alone can produce thousands of incidents a day,
        // and this endpoint is polled. Only the timeline needs per-row data, and only two columns.
        var inRange = db.IdsIncidents.AsNoTracking().Where(i => i.LastSeenAt >= since);
        var totals = await inRange
            .GroupBy(_ => 1)
            .Select(g => new
            {
                Count = g.Count(),
                Unacknowledged = g.Count(i => i.AcknowledgedAt == null && i.Severity >= IdsSeverity.Warning),
            })
            .FirstOrDefaultAsync(ct);
        var ruleCounts = await inRange
            .GroupBy(i => i.RuleId)
            .Select(g => new { g.Key, Count = g.Count() })
            .OrderByDescending(g => g.Count).Take(10)
            .ToListAsync(ct);
        var clientCounts = await inRange
            .Where(i => i.ClientKey != null)
            .GroupBy(i => i.ClientKey!)
            .Select(g => new { g.Key, Ip = g.Max(i => i.ClientIp), Count = g.Count() })
            .OrderByDescending(g => g.Count).Take(10)
            .ToListAsync(ct);
        var starts = await inRange
            .Where(i => i.FirstSeenAt >= since)
            .Select(i => new { i.FirstSeenAt, i.Severity })
            .ToListAsync(ct);

        var bucket = hours <= 48 ? TimeSpan.FromHours(1) : hours <= 24 * 14 ? TimeSpan.FromHours(6) : TimeSpan.FromDays(1);
        DateTime Floor(DateTime t) => new(t.Ticks - t.Ticks % bucket.Ticks, DateTimeKind.Utc);
        var buckets = new Dictionary<DateTime, (int Info, int Warning, int Critical)>();
        foreach (var s in starts)
        {
            var b = buckets.GetValueOrDefault(Floor(s.FirstSeenAt));
            buckets[Floor(s.FirstSeenAt)] = s.Severity switch
            {
                IdsSeverity.Critical => (b.Info, b.Warning, b.Critical + 1),
                IdsSeverity.Warning => (b.Info, b.Warning + 1, b.Critical),
                _ => (b.Info + 1, b.Warning, b.Critical),
            };
        }
        var timeline = new List<IdsTimelineBucketDto>();
        for (var t = Floor(since); t <= now; t += bucket)
        {
            var b = buckets.GetValueOrDefault(t);
            timeline.Add(new IdsTimelineBucketDto(t, b.Info, b.Warning, b.Critical));
        }

        var byRule = ruleCounts
            .Select(g => new IdsCountDto(g.Key, ruleStore.Current.Find(g.Key)?.Title ?? g.Key, g.Count))
            .ToList();
        var byClient = clientCounts
            .Select(g => new IdsCountDto(g.Key, ids.ClientName(g.Key, g.Ip) ?? g.Ip ?? g.Key, g.Count))
            .ToList();

        return Ok(new IdsSummaryDto(
            open.Where(o => o.Severity == IdsSeverity.Critical).Sum(o => o.Count),
            open.Where(o => o.Severity == IdsSeverity.Warning).Sum(o => o.Count),
            open.Where(o => o.Severity == IdsSeverity.Info).Sum(o => o.Count),
            totals?.Unacknowledged ?? 0,
            totals?.Count ?? 0,
            byRule,
            byClient,
            timeline));
    }

    // ── Live (Connections page) ──

    // Polled every 5 s by every open Connections page: names come from the IDS's cached roster, not the database
    [HttpGet("live")]
    public ActionResult<List<IdsLiveFindingDto>> GetLive()
    {
        var result = ids.GetLiveFindings()
            .Select(l =>
            {
                var f = l.Finding;
                return new IdsLiveFindingDto(f.Key, f.RuleId, ruleStore.Current.Find(f.RuleId)?.Title ?? f.RuleId, [.. f.Why],
                    SeverityName(f.Severity), f.Title, f.Detail,
                    f.ClientKey, f.ClientIp, ids.ClientName(f.ClientMac, f.ClientIp),
                    f.PeerIp, f.PeerDomain, f.Port, [.. f.FlowIds], l.IncidentId, f.Persist);
            })
            .OrderByDescending(f => SeverityRank(f.Severity))
            .ThenBy(f => f.Title)
            .ToList();
        return Ok(result);
    }

    // ── Rules and mutes ──

    [HttpGet("rules")]
    public async Task<ActionResult<List<IdsRuleDto>>> GetRules()
    {
        var now = DateTime.UtcNow;
        var active = await db.IdsSuppressions.AsNoTracking()
            .Where(s => s.Enabled && (s.ExpiresAt == null || s.ExpiresAt > now))
            .ToListAsync();
        var mutedRules = active.Where(IdsMute.IsRuleOnly).SelectMany(s => s.RuleIds).ToHashSet();
        var customized = ruleStore.Status.CustomizedRules;
        return Ok(ruleStore.Current.Rules
            .Select(r => new IdsRuleDto(r.Id, r.Title, r.Source, SeverityName(r.Severity), r.Description, mutedRules.Contains(r.Id),
                r.Enabled, customized.Contains(r.Id)))
            .ToList());
    }

    /// <summary>Where the rules come from, and why the override file was rejected if it was.</summary>
    [HttpGet("rules/status")]
    public ActionResult<IdsRuleFileStatusDto> GetRuleStatus() => Ok(RuleStatusDto(ruleStore.Status));

    /// <summary>The built-in rules with the override file applied — copy from here to start an override.</summary>
    [HttpGet("rules/effective")]
    public ContentResult GetEffectiveRules() => Content(ruleStore.EffectiveJson, "application/json");

    /// <summary>Re-reads the override file now instead of waiting for the next change check.</summary>
    [HttpPost("rules/reload")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public ActionResult<IdsRuleFileStatusDto> ReloadRules() => Ok(RuleStatusDto(ruleStore.Reload()));

    private static IdsRuleFileStatusDto RuleStatusDto(IdsRuleFileStatus s) =>
        new(s.Path, s.Exists, s.LoadedAt, s.FileModifiedAt, s.Error, [.. s.CustomizedRules]);

    [HttpGet("suppressions")]
    public async Task<ActionResult<List<IdsSuppressionDto>>> GetSuppressions()
    {
        var rows = await db.IdsSuppressions.AsNoTracking().OrderByDescending(s => s.CreatedAt).ToListAsync();
        return Ok(rows.Select(ToDto).ToList());
    }

    [HttpPost("suppressions")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<ActionResult<IdsSuppressionDto>> CreateSuppression([FromBody] IdsSuppressionSaveDto dto)
    {
        var now = DateTime.UtcNow;
        var suppression = new IdsSuppression { Id = Guid.NewGuid(), CreatedBy = CurrentUser(), CreatedAt = now };
        if (Apply(suppression, dto, now) is { } error) return Problem(statusCode: 400, title: error);
        db.IdsSuppressions.Add(suppression);

        if (dto.AcknowledgeOpen) await AcknowledgeMatchingAsync(suppression, now);
        await AuditHelper.LogAsync(db, hub, HttpContext, "Create", "IdsSuppression", suppression.Id.ToString(), Describe(suppression));
        await db.SaveChangesAsync();
        await ids.ReloadSuppressionsAsync(HttpContext.RequestAborted);
        return CreatedAtAction(nameof(GetSuppressions), ToDto(suppression));
    }

    [HttpPut("suppressions/{id:guid}")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<ActionResult<IdsSuppressionDto>> UpdateSuppression(Guid id, [FromBody] IdsSuppressionSaveDto dto)
    {
        var suppression = await db.IdsSuppressions.FindAsync(id);
        if (suppression is null) return NotFound();
        var now = DateTime.UtcNow;
        if (Apply(suppression, dto, now) is { } error) return Problem(statusCode: 400, title: error);

        if (dto.AcknowledgeOpen) await AcknowledgeMatchingAsync(suppression, now);
        await AuditHelper.LogAsync(db, hub, HttpContext, "Update", "IdsSuppression", id.ToString(), Describe(suppression));
        await db.SaveChangesAsync();
        await ids.ReloadSuppressionsAsync(HttpContext.RequestAborted);
        return Ok(ToDto(suppression));
    }

    /// <summary>Validates <paramref name="dto"/> and copies it onto the row; returns the problem, if any.</summary>
    private string? Apply(IdsSuppression s, IdsSuppressionSaveDto dto, DateTime now)
    {
        var ruleIds = (dto.RuleIds ?? []).Select(Blank).OfType<string>().Distinct(StringComparer.Ordinal).ToList();
        var clients = (dto.Clients ?? []).Select(Blank).OfType<string>()
            .Select(c => c.Contains(':') && c.Length == 17 ? c.ToUpperInvariant() : c)
            .Distinct(StringComparer.OrdinalIgnoreCase).ToList();
        var peer = Blank(dto.Peer)?.ToLowerInvariant();
        var name = Blank(dto.Name);
        var reason = Blank(dto.Reason);

        if (ruleIds.Count > 100 || clients.Count > 100) return "At most 100 rules and 100 clients";
        if (ruleIds.FirstOrDefault(r => ruleStore.Current.Find(r) == null) is { } unknown) return $"Unknown rule '{unknown}'";
        if (clients.Any(c => c.Length > 45) || peer is { Length: > 255 } || name is { Length: > 100 } || reason is { Length: > 500 })
            return "Value too long";

        var ports = IdsMute.NormalizePorts(dto.Ports, out var portError);
        if (portError != null) return $"Destination port: {portError}";
        var sourcePorts = IdsMute.NormalizePorts(dto.SourcePorts, out var sourcePortError);
        if (sourcePortError != null) return $"Source port: {sourcePortError}";
        if (ports is { Length: > 200 } || sourcePorts is { Length: > 200 }) return "Port list too long";

        var protocol = Blank(dto.Protocol)?.ToUpperInvariant();
        if (protocol is "ANY") protocol = null;
        if (protocol != null && !IdsMute.Protocols.Contains(protocol)) return $"Protocol must be one of {string.Join(", ", IdsMute.Protocols)}";

        var direction = Blank(dto.Direction)?.ToLowerInvariant();
        if (direction is "any" or "both") direction = null;
        if (direction is not (null or IdsMute.Inbound or IdsMute.Outbound)) return "Direction must be inbound or outbound";

        IdsSeverity? maxSeverity = null;
        if (Blank(dto.MaxSeverity) is { } severityText && !severityText.Equals("any", StringComparison.OrdinalIgnoreCase))
        {
            if (ParseSeverity(severityText) is not IdsSeverity parsed) return "Severity must be info, warning or critical";
            maxSeverity = parsed;
        }

        if (!dto.KeepExpiry && dto.DurationHours is <= 0 or > 24 * 3650) return "Duration out of range";

        s.Name = name;
        s.Enabled = dto.Enabled;
        s.RuleIds = ruleIds;
        s.Clients = clients;
        s.Peer = peer;
        s.Ports = ports;
        s.SourcePorts = sourcePorts;
        s.Protocol = protocol;
        s.Direction = direction;
        s.MaxSeverity = maxSeverity;
        s.Reason = reason;
        if (!dto.KeepExpiry) s.ExpiresAt = dto.DurationHours is int h ? now.AddHours(h) : null;

        return IdsMute.HasCriteria(s) ? null : "A mute needs at least a rule, client, peer, port, protocol, direction or severity";
    }

    private async Task AcknowledgeMatchingAsync(IdsSuppression suppression, DateTime now)
    {
        var mute = IdsMute.Compile(suppression);
        var user = CurrentUser();
        var open = await db.IdsIncidents.Where(i => i.ResolvedAt == null && i.AcknowledgedAt == null).ToListAsync();
        foreach (var i in open.Where(i => mute.Matches(IdsMuteTarget.Of(i), now)))
        {
            i.AcknowledgedAt = now;
            i.AcknowledgedBy = user;
        }
    }

    [HttpDelete("suppressions/{id:guid}")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<IActionResult> DeleteSuppression(Guid id)
    {
        var row = await db.IdsSuppressions.FindAsync(id);
        if (row is null) return NotFound();
        db.IdsSuppressions.Remove(row);
        await AuditHelper.LogAsync(db, hub, HttpContext, "Delete", "IdsSuppression", id.ToString(), Describe(row));
        await db.SaveChangesAsync();
        await ids.ReloadSuppressionsAsync(HttpContext.RequestAborted);
        return NoContent();
    }

    // ── Threat-intel feeds and settings ──

    [HttpGet("feeds")]
    public ActionResult<List<IdsFeedDto>> GetFeeds() => Ok(FeedDtos());

    [HttpPut("feeds/{id}")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<ActionResult<List<IdsFeedDto>>> SetFeedEnabled(string id, [FromQuery] bool enabled)
    {
        if (ThreatIntelService.Feeds.All(f => f.Id != id)) return NotFound();
        var key = ThreatIntelService.SettingKey(id);
        var setting = await db.AppSettings.FindAsync(key);
        if (setting is null) db.AppSettings.Add(new AppSetting { Key = key, Value = enabled ? "true" : "false" });
        else setting.Value = enabled ? "true" : "false";
        await AuditHelper.LogAsync(db, hub, HttpContext, "Update", "ThreatIntelFeed", id, enabled ? "Enabled" : "Disabled");
        await db.SaveChangesAsync();
        threatIntel.RequestRefresh(force: false);
        return Ok(FeedDtos());
    }

    /// <summary>Stores (encrypted) or removes the abuse.ch Auth-Key the URLhaus and ThreatFox feeds need.</summary>
    [HttpPut("feeds/abusech-key")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<ActionResult<List<IdsFeedDto>>> SetAbuseChAuthKey([FromBody] AbuseChAuthKeyDto dto)
    {
        var value = dto.AuthKey?.Trim();
        if (!string.IsNullOrEmpty(value) && (value.Length > 200 || value.Any(c => !char.IsAsciiLetterOrDigit(c))))
            return BadRequest(new { error = "An abuse.ch Auth-Key consists of letters and digits only" });

        var setting = await db.AppSettings.FindAsync(ThreatIntelService.AbuseChAuthKeySetting);
        if (string.IsNullOrEmpty(value))
        {
            if (setting != null) db.AppSettings.Remove(setting);
        }
        else if (setting is null)
            db.AppSettings.Add(new AppSetting { Key = ThreatIntelService.AbuseChAuthKeySetting, Value = credentials.Protect(value) });
        else
            setting.Value = credentials.Protect(value);

        await AuditHelper.LogAsync(db, hub, HttpContext, "Update", "ThreatIntelFeed", "abuse.ch", string.IsNullOrEmpty(value) ? "Auth-Key removed" : "Auth-Key set");
        await db.SaveChangesAsync();
        threatIntel.RequestRefresh(force: true);
        return Ok(FeedDtos());
    }

    /// <summary>Re-downloads every enabled feed in the background.</summary>
    [HttpPost("feeds/refresh")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public ActionResult RefreshFeeds()
    {
        threatIntel.RequestRefresh(force: true);
        return Accepted();
    }

    [HttpGet("settings")]
    public async Task<ActionResult<IdsSettingsDto>> GetSettings()
    {
        var value = await db.AppSettings.AsNoTracking().Where(s => s.Key == "ids.addressLists").Select(s => s.Value).FirstOrDefaultAsync();
        return Ok(new IdsSettingsDto(string.IsNullOrWhiteSpace(value)
            ? [.. DefaultAddressListPatterns]
            : [.. value.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)]));
    }

    [HttpPut("settings")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<ActionResult<IdsSettingsDto>> UpdateSettings([FromBody] IdsSettingsDto dto)
    {
        var patterns = dto.AddressListPatterns.Select(p => p.Trim()).Where(p => p.Length > 0 && !p.Contains(',')).Distinct().ToList();
        var value = string.Join(',', patterns);
        if (value.Length > 500) return Problem(statusCode: 400, title: "Too many address-list patterns");
        var setting = await db.AppSettings.FindAsync("ids.addressLists");
        if (setting is null) db.AppSettings.Add(new AppSetting { Key = "ids.addressLists", Value = value });
        else setting.Value = value;
        await AuditHelper.LogAsync(db, hub, HttpContext, "Update", "IdsSettings", null, $"Address lists: {value}");
        await db.SaveChangesAsync();
        return Ok(new IdsSettingsDto(patterns.Count > 0 ? patterns : [.. DefaultAddressListPatterns]));
    }

    private IReadOnlyList<string> DefaultAddressListPatterns => ruleStore.Current.Params(IdsRuleCatalog.AddressList).Strings("patterns");

    // ── Helpers ──

    private static IQueryable<IdsIncident> Filter(IQueryable<IdsIncident> query, int hours, string? severity, string? rule,
        string? client, string status, bool unacknowledged, string? search)
    {
        var since = DateTime.UtcNow.AddHours(-Math.Clamp(hours, 1, MaxHours));
        query = query.Where(i => i.LastSeenAt >= since);
        if (ParseSeverity(severity) is IdsSeverity min) query = query.Where(i => i.Severity >= min);
        if (!string.IsNullOrWhiteSpace(rule))
        {
            var rules = rule.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
            query = query.Where(i => rules.Contains(i.RuleId));
        }
        if (!string.IsNullOrWhiteSpace(client))
        {
            var c = client.Trim();
            var upper = c.ToUpperInvariant();
            query = query.Where(i => i.ClientKey == c || i.ClientKey == upper || i.ClientIp == c || i.ClientMac == upper);
        }
        query = status switch
        {
            "open" => query.Where(i => i.ResolvedAt == null),
            "resolved" => query.Where(i => i.ResolvedAt != null),
            _ => query,
        };
        if (unacknowledged) query = query.Where(i => i.AcknowledgedAt == null);
        if (!string.IsNullOrWhiteSpace(search))
        {
            var term = search.Trim().ToLower();
            query = query.Where(i => i.Title.ToLower().Contains(term) || i.Detail.ToLower().Contains(term)
                || (i.PeerIp != null && i.PeerIp.Contains(term)) || (i.PeerDomain != null && i.PeerDomain.Contains(term))
                || (i.ClientIp != null && i.ClientIp.Contains(term)));
        }
        return query;
    }

    private IdsIncidentDto ToDto(IdsIncident i, ClientDirectorySnapshot names)
    {
        var rule = ruleStore.Current.Find(i.RuleId);
        var client = names.Resolve(i.ClientMac ?? i.ClientKey, i.ClientIp);
        return new IdsIncidentDto(i.Id, i.RuleId, rule?.Title ?? i.RuleId, rule?.Source ?? "", SeverityName(i.Severity),
            i.Title, i.Detail, i.DeviceId, i.ClientKey, i.ClientIp, i.ClientMac, client?.Name, client?.Id,
            i.PeerIp, i.PeerDomain, i.Port, i.Protocol, i.FirstSeenAt, i.LastSeenAt, i.ResolvedAt, i.ResolvedAt == null,
            i.HitCount, i.PeakMetric, i.AcknowledgedAt, i.AcknowledgedBy);
    }

    private static IdsSuppressionDto ToDto(IdsSuppression s) =>
        new(s.Id, s.Name, s.Enabled, [.. s.RuleIds], [.. s.Clients], s.Peer, s.Ports, s.SourcePorts, s.Protocol, s.Direction,
            s.MaxSeverity is IdsSeverity max ? SeverityName(max) : null, s.Reason, s.CreatedBy, s.CreatedAt, s.ExpiresAt);

    private List<IdsFeedDto> FeedDtos() => [.. threatIntel.GetStatus().Select(s => new IdsFeedDto(
        s.Feed.Id, s.Feed.Name, s.Feed.Description, s.Feed.Kind.ToString(), SeverityName(s.Feed.Severity), s.Feed.InfoUrl,
        s.Enabled, s.Entries, s.UpdatedAt, s.Error, s.Feed.RequiresAuthKey, threatIntel.HasAbuseChAuthKey))];

    private static string Describe(IdsSuppression s) =>
        string.Join(", ", new[]
        {
            s.Name != null ? $"\"{s.Name}\"" : null,
            s.Enabled ? null : "disabled",
            s.RuleIds.Count > 0 ? $"rules {string.Join("/", s.RuleIds)}" : null,
            s.Clients.Count > 0 ? $"clients {string.Join("/", s.Clients)}" : null,
            s.Peer != null ? $"peer {s.Peer}" : null,
            s.Ports != null ? $"port {s.Ports}" : null,
            s.SourcePorts != null ? $"source port {s.SourcePorts}" : null,
            s.Protocol != null ? $"protocol {s.Protocol}" : null,
            s.Direction,
            s.MaxSeverity is IdsSeverity max ? $"up to {SeverityName(max)}" : null,
        }.Where(p => p != null));

    public static string SeverityName(IdsSeverity s) => s.ToString().ToLowerInvariant();

    private static int SeverityRank(string s) => s switch { "critical" => 3, "warning" => 2, _ => 1 };

    private static IdsSeverity? ParseSeverity(string? s) =>
        Enum.TryParse<IdsSeverity>(s, ignoreCase: true, out var v) && Enum.IsDefined(v) ? v : null;

    private static string? Blank(string? s) => string.IsNullOrWhiteSpace(s) ? null : s.Trim();

    private string? CurrentUser() =>
        User.FindFirst(ClaimTypes.Name)?.Value ?? User.FindFirst("preferred_username")?.Value;
}
