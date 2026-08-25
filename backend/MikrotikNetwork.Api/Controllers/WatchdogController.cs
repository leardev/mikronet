using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.AspNetCore.SignalR;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;
using System.Net;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
[Authorize(Policy = AuthConstants.ViewerPolicy)]
public class WatchdogController(AppDbContext db, IHubContext<NetworkHub> hub) : ControllerBase
{
    private const int MinIntervalSeconds = 10;
    private const int MaxEvents = 500;

    [HttpGet]
    public async Task<ActionResult<WatchdogOverviewDto>> GetOverview([FromQuery] double hours = 24, [FromQuery] int limit = 200)
    {
        var targets = await db.WatchdogTargets.OrderBy(t => t.SortOrder).ThenBy(t => t.Label).ToListAsync();
        var events = await QueryEventsAsync(hours, null, limit);

        var summary = new WatchdogSummaryDto(
            targets.Count,
            targets.Count(t => t.Enabled),
            targets.Count(t => t.Enabled && t.LastCheckedAt is not null && !t.LastSuccess),
            events.Count(e => e.Kind != nameof(WatchdogEventKind.Baseline)));

        return Ok(new WatchdogOverviewDto(summary, targets.Select(ToDto).ToList(), events));
    }

    [HttpGet("targets")]
    public async Task<ActionResult<IReadOnlyList<WatchdogTargetDto>>> GetTargets()
    {
        var targets = await db.WatchdogTargets.OrderBy(t => t.SortOrder).ThenBy(t => t.Label).ToListAsync();
        return Ok(targets.Select(ToDto).ToList());
    }

    [HttpGet("targets/{id:guid}")]
    public async Task<ActionResult<WatchdogTargetDto>> GetTarget(Guid id)
    {
        var target = await db.WatchdogTargets.FindAsync(id);
        if (target is null) return NotFound();
        return Ok(ToDto(target));
    }

    [HttpGet("targets/{id:guid}/checks")]
    public async Task<ActionResult<IReadOnlyList<WatchdogCheckPointDto>>> GetChecks(Guid id, [FromQuery] double hours = 24)
    {
        if (!await db.WatchdogTargets.AnyAsync(t => t.Id == id)) return NotFound();

        var since = DateTime.UtcNow.AddHours(-Math.Clamp(hours, 0.01, 24 * 90));
        var checks = await db.WatchdogChecks
            .Where(c => c.WatchdogTargetId == id && c.Timestamp >= since)
            .OrderBy(c => c.Timestamp)
            .Select(c => new WatchdogCheckPointDto(c.Timestamp, c.Success, c.LatencyMs, c.Value, c.Error))
            .ToListAsync();

        return Ok(checks);
    }

    [HttpGet("events")]
    public async Task<ActionResult<IReadOnlyList<WatchdogEventDto>>> GetEvents(
        [FromQuery] double hours = 24, [FromQuery] Guid? targetId = null, [FromQuery] int limit = 200)
    {
        return Ok(await QueryEventsAsync(hours, targetId, limit));
    }

    [HttpPost("targets")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<ActionResult<WatchdogTargetDto>> CreateTarget([FromBody] WatchdogTargetCreateDto dto)
    {
        if (string.IsNullOrWhiteSpace(dto.Label)) return BadRequest(new { error = "Label is required" });
        if (string.IsNullOrWhiteSpace(dto.Hostname)) return BadRequest(new { error = "Hostname is required" });
        if (!Enum.TryParse<WatchdogCheckType>(dto.CheckType, true, out var checkType))
            return BadRequest(new { error = $"Invalid check type: {dto.CheckType}" });

        var hostname = dto.Hostname.Trim();
        if (await db.WatchdogTargets.AnyAsync(t => t.Hostname == hostname && t.CheckType == checkType))
            return Conflict(new { error = $"A {checkType} check for '{hostname}' already exists" });

        if (!TryNormalizeDnsServer(dto.DnsServer, out var dnsServer))
            return BadRequest(new { error = $"Invalid DNS server: {dto.DnsServer}" });

        var target = new WatchdogTarget
        {
            Id = Guid.NewGuid(),
            Label = dto.Label.Trim(),
            Hostname = hostname,
            CheckType = checkType,
            DnsServer = dnsServer,
            CheckIntervalSeconds = Math.Max(MinIntervalSeconds, dto.CheckIntervalSeconds ?? 180),
            SortOrder = dto.SortOrder ?? 0,
            LatencyWindowMinutes = Math.Max(1, dto.LatencyWindowMinutes ?? 15),
            LatencyChangePercent = Math.Max(1, dto.LatencyChangePercent ?? 50),
            Enabled = true
        };

        db.WatchdogTargets.Add(target);
        await AuditHelper.LogAsync(db, hub, HttpContext, "Create", "WatchdogTarget", target.Id.ToString(),
            $"Created {target.CheckType} watchdog for '{target.Hostname}'");
        await db.SaveChangesAsync();

        return CreatedAtAction(nameof(GetTarget), new { id = target.Id }, ToDto(target));
    }

    [HttpPut("targets/{id:guid}")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<ActionResult<WatchdogTargetDto>> UpdateTarget(Guid id, [FromBody] WatchdogTargetUpdateDto dto)
    {
        var target = await db.WatchdogTargets.FindAsync(id);
        if (target is null) return NotFound();

        if (dto.CheckType is not null)
        {
            if (!Enum.TryParse<WatchdogCheckType>(dto.CheckType, true, out var checkType))
                return BadRequest(new { error = $"Invalid check type: {dto.CheckType}" });
            target.CheckType = checkType;
        }

        if (!string.IsNullOrWhiteSpace(dto.Label)) target.Label = dto.Label.Trim();
        if (!string.IsNullOrWhiteSpace(dto.Hostname) && dto.Hostname.Trim() != target.Hostname)
        {
            target.Hostname = dto.Hostname.Trim();
            // The stored baseline belongs to the old hostname.
            target.LastValue = null;
            target.LastCheckedAt = null;
        }
        if (dto.DnsServer is not null)
        {
            if (!TryNormalizeDnsServer(dto.DnsServer, out var dnsServer))
                return BadRequest(new { error = $"Invalid DNS server: {dto.DnsServer}" });
            if (dnsServer != target.DnsServer)
            {
                target.DnsServer = dnsServer;
                // Another resolver may legitimately answer differently — don't report that as a change.
                target.LastValue = null;
                target.LastCheckedAt = null;
            }
        }
        if (dto.CheckIntervalSeconds.HasValue) target.CheckIntervalSeconds = Math.Max(MinIntervalSeconds, dto.CheckIntervalSeconds.Value);
        if (dto.SortOrder.HasValue) target.SortOrder = dto.SortOrder.Value;
        if (dto.LatencyWindowMinutes.HasValue) target.LatencyWindowMinutes = Math.Max(1, dto.LatencyWindowMinutes.Value);
        if (dto.LatencyChangePercent.HasValue) target.LatencyChangePercent = Math.Max(1, dto.LatencyChangePercent.Value);
        if (dto.Enabled.HasValue) target.Enabled = dto.Enabled.Value;

        await AuditHelper.LogAsync(db, hub, HttpContext, "Update", "WatchdogTarget", target.Id.ToString(),
            $"Updated watchdog '{target.Label}'");
        await db.SaveChangesAsync();
        return Ok(ToDto(target));
    }

    [HttpDelete("targets/{id:guid}")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<IActionResult> DeleteTarget(Guid id)
    {
        var target = await db.WatchdogTargets.FindAsync(id);
        if (target is null) return NotFound();

        var label = target.Label;
        db.WatchdogTargets.Remove(target);
        await AuditHelper.LogAsync(db, hub, HttpContext, "Delete", "WatchdogTarget", id.ToString(),
            $"Deleted watchdog '{label}'");
        await db.SaveChangesAsync();
        return NoContent();
    }

    [HttpPost("targets/{id:guid}/check")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<ActionResult<WatchdogTargetDto>> RunCheckNow(Guid id, [FromServices] WatchdogService watchdog, CancellationToken ct)
    {
        if (!await watchdog.RunSingleCheckAsync(id, ct)) return NotFound();

        var target = await db.WatchdogTargets.AsNoTracking().FirstOrDefaultAsync(t => t.Id == id, ct);
        return target is null ? NotFound() : Ok(ToDto(target));
    }

    private async Task<List<WatchdogEventDto>> QueryEventsAsync(double hours, Guid? targetId, int limit)
    {
        var since = DateTime.UtcNow.AddHours(-Math.Clamp(hours, 0.01, 24 * 365));
        var query = db.WatchdogEvents.Where(e => e.Timestamp >= since);
        if (targetId.HasValue) query = query.Where(e => e.WatchdogTargetId == targetId.Value);

        return await query
            .OrderByDescending(e => e.Timestamp)
            .Take(Math.Clamp(limit, 1, MaxEvents))
            .Select(e => new WatchdogEventDto(
                e.Id,
                e.WatchdogTargetId,
                e.WatchdogTarget.Label,
                e.WatchdogTarget.Hostname,
                e.CheckType.ToString(),
                e.Kind.ToString(),
                e.PreviousValue,
                e.CurrentValue,
                e.Message,
                e.Timestamp))
            .ToListAsync();
    }

    private static WatchdogTargetDto ToDto(WatchdogTarget t) => new(
        t.Id, t.Label, t.Hostname, t.CheckType.ToString(), t.DnsServer, t.CheckIntervalSeconds, t.Enabled, t.SortOrder,
        t.LatencyWindowMinutes, t.LatencyChangePercent, t.LastValue, t.LastLatencyMs, t.LastSuccess,
        t.LastError, t.LastCheckedAt, t.LastChangedAt);

    /// <summary>An empty value clears the override and falls back to the system resolver.</summary>
    private static bool TryNormalizeDnsServer(string? value, out string? normalized)
    {
        normalized = null;
        if (string.IsNullOrWhiteSpace(value)) return true;

        var trimmed = value.Trim();
        if (!IPAddress.TryParse(trimmed, out _) && !IPEndPoint.TryParse(trimmed, out _)) return false;

        normalized = trimmed;
        return true;
    }
}
