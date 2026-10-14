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
    ThreatIntelService threatIntel,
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

        var names = await LoadClientNamesAsync(ct);
        return Ok(new IdsIncidentPageDto([.. rows.Select(r => ToDto(r, names))], total, page, pageSize));
    }

    [HttpGet("incidents/{id:long}")]
    public async Task<ActionResult<IdsIncidentDetailDto>> GetIncident(long id, CancellationToken ct)
    {
        var row = await db.IdsIncidents.AsNoTracking().FirstOrDefaultAsync(i => i.Id == id, ct);
        if (row is null) return NotFound();
        var names = await LoadClientNamesAsync(ct);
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
        return Ok(ToDto(row, await LoadClientNamesAsync()));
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
            .Select(g => new IdsCountDto(g.Key, IdsRuleCatalog.Find(g.Key)?.Title ?? g.Key, g.Count))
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
                return new IdsLiveFindingDto(f.Key, f.RuleId, SeverityName(f.Severity), f.Title, f.Detail,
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
        var mutedRules = await db.IdsSuppressions.AsNoTracking()
            .Where(s => s.RuleId != null && s.Client == null && s.Peer == null && s.Port == null && (s.ExpiresAt == null || s.ExpiresAt > now))
            .Select(s => s.RuleId!)
            .ToListAsync();
        return Ok(IdsRuleCatalog.All
            .Select(r => new IdsRuleDto(r.Id, r.Title, r.Source, SeverityName(r.DefaultSeverity), r.Description, mutedRules.Contains(r.Id)))
            .ToList());
    }

    [HttpGet("suppressions")]
    public async Task<ActionResult<List<IdsSuppressionDto>>> GetSuppressions()
    {
        var rows = await db.IdsSuppressions.AsNoTracking().OrderByDescending(s => s.CreatedAt).ToListAsync();
        return Ok(rows.Select(ToDto).ToList());
    }

    [HttpPost("suppressions")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<ActionResult<IdsSuppressionDto>> CreateSuppression([FromBody] IdsSuppressionCreateDto dto)
    {
        var ruleId = Blank(dto.RuleId);
        var client = Blank(dto.Client);
        var peer = Blank(dto.Peer)?.ToLowerInvariant();
        if (ruleId == null && client == null && peer == null && dto.Port == null)
            return Problem(statusCode: 400, title: "A mute needs at least a rule, client, peer or port");
        if (ruleId != null && IdsRuleCatalog.Find(ruleId) == null)
            return Problem(statusCode: 400, title: $"Unknown rule '{ruleId}'");
        if (client is { Length: > 45 } || peer is { Length: > 255 } || dto.Reason is { Length: > 500 })
            return Problem(statusCode: 400, title: "Value too long");
        if (dto.Port is < 0 or > 65535 || dto.DurationHours is <= 0 or > 24 * 3650)
            return Problem(statusCode: 400, title: "Port or duration out of range");

        var now = DateTime.UtcNow;
        var suppression = new IdsSuppression
        {
            Id = Guid.NewGuid(),
            RuleId = ruleId,
            Client = client?.Contains(':') == true && client.Length == 17 ? client.ToUpperInvariant() : client,
            Peer = peer,
            Port = dto.Port,
            Reason = Blank(dto.Reason),
            CreatedBy = CurrentUser(),
            CreatedAt = now,
            ExpiresAt = dto.DurationHours is int h ? now.AddHours(h) : null,
        };
        db.IdsSuppressions.Add(suppression);

        if (dto.AcknowledgeOpen)
        {
            var user = CurrentUser();
            var open = await db.IdsIncidents.Where(i => i.ResolvedAt == null && i.AcknowledgedAt == null).ToListAsync();
            foreach (var i in open.Where(i => IdsService.Matches(suppression, i.RuleId, i.ClientKey, i.ClientIp, i.ClientMac, i.PeerIp, i.PeerDomain, i.Port, now)))
            {
                i.AcknowledgedAt = now;
                i.AcknowledgedBy = user;
            }
        }

        await AuditHelper.LogAsync(db, hub, HttpContext, "Create", "IdsSuppression", suppression.Id.ToString(), Describe(suppression));
        await db.SaveChangesAsync();
        await ids.ReloadSuppressionsAsync(HttpContext.RequestAborted);
        return CreatedAtAction(nameof(GetSuppressions), ToDto(suppression));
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
            ? [.. AddressListRules.DefaultPatterns]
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
        return Ok(new IdsSettingsDto(patterns.Count > 0 ? patterns : [.. AddressListRules.DefaultPatterns]));
    }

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

    private sealed class ClientNames(Dictionary<string, (long Id, string Name)> byMac, Dictionary<string, (long Id, string Name)> byIp)
    {
        public (long Id, string Name)? Resolve(string? macOrKey, string? ip)
        {
            if (macOrKey != null && byMac.TryGetValue(macOrKey, out var m)) return m;
            if (macOrKey != null && byIp.TryGetValue(macOrKey, out var k)) return k;
            if (ip != null && byIp.TryGetValue(ip, out var i)) return i;
            return null;
        }
    }

    private async Task<ClientNames> LoadClientNamesAsync(CancellationToken ct = default)
    {
        var clients = await db.Clients.AsNoTracking()
            .Select(c => new { c.Id, c.MacAddress, c.IpAddress, c.Ipv6Address, c.DisplayName, c.Hostname })
            .ToListAsync(ct);
        var byMac = new Dictionary<string, (long, string)>(StringComparer.OrdinalIgnoreCase);
        var byIp = new Dictionary<string, (long, string)>(StringComparer.OrdinalIgnoreCase);
        foreach (var c in clients)
        {
            var entry = (c.Id, c.DisplayName ?? c.Hostname ?? c.MacAddress);
            byMac.TryAdd(c.MacAddress, entry);
            if (!string.IsNullOrEmpty(c.IpAddress)) byIp.TryAdd(c.IpAddress, entry);
            if (c.Ipv6Address != null)
                foreach (var ip6 in c.Ipv6Address.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
                    byIp.TryAdd(ip6, entry);
        }
        return new ClientNames(byMac, byIp);
    }

    private static IdsIncidentDto ToDto(IdsIncident i, ClientNames names)
    {
        var rule = IdsRuleCatalog.Find(i.RuleId);
        var client = names.Resolve(i.ClientMac ?? i.ClientKey, i.ClientIp);
        return new IdsIncidentDto(i.Id, i.RuleId, rule?.Title ?? i.RuleId, rule?.Source ?? "", SeverityName(i.Severity),
            i.Title, i.Detail, i.DeviceId, i.ClientKey, i.ClientIp, i.ClientMac, client?.Name, client?.Id,
            i.PeerIp, i.PeerDomain, i.Port, i.Protocol, i.FirstSeenAt, i.LastSeenAt, i.ResolvedAt, i.ResolvedAt == null,
            i.HitCount, i.PeakMetric, i.AcknowledgedAt, i.AcknowledgedBy);
    }

    private static IdsSuppressionDto ToDto(IdsSuppression s) =>
        new(s.Id, s.RuleId, s.Client, s.Peer, s.Port, s.Reason, s.CreatedBy, s.CreatedAt, s.ExpiresAt);

    private List<IdsFeedDto> FeedDtos() => [.. threatIntel.GetStatus().Select(s => new IdsFeedDto(
        s.Feed.Id, s.Feed.Name, s.Feed.Description, s.Feed.Kind.ToString(), SeverityName(s.Feed.Severity), s.Feed.InfoUrl,
        s.Enabled, s.Entries, s.UpdatedAt, s.Error))];

    private static string Describe(IdsSuppression s) =>
        string.Join(", ", new[]
        {
            s.RuleId != null ? $"rule {s.RuleId}" : null,
            s.Client != null ? $"client {s.Client}" : null,
            s.Peer != null ? $"peer {s.Peer}" : null,
            s.Port != null ? $"port {s.Port}" : null,
        }.Where(p => p != null));

    public static string SeverityName(IdsSeverity s) => s.ToString().ToLowerInvariant();

    private static int SeverityRank(string s) => s switch { "critical" => 3, "warning" => 2, _ => 1 };

    private static IdsSeverity? ParseSeverity(string? s) =>
        Enum.TryParse<IdsSeverity>(s, ignoreCase: true, out var v) && Enum.IsDefined(v) ? v : null;

    private static string? Blank(string? s) => string.IsNullOrWhiteSpace(s) ? null : s.Trim();

    private string? CurrentUser() =>
        User.FindFirst(ClaimTypes.Name)?.Value ?? User.FindFirst("preferred_username")?.Value;
}
