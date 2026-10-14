using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.AspNetCore.SignalR;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
[Authorize(Policy = AuthConstants.AdminPolicy)]
public class AlertsController(AppDbContext db, IHubContext<NetworkHub> hub) : ControllerBase
{
    // === Alert Rules CRUD ===

    [HttpGet("rules")]
    public async Task<ActionResult<List<AlertRuleDto>>> GetRules()
    {
        var rules = await db.AlertRules.OrderBy(r => r.Name).ToListAsync();
        return Ok(rules.Select(ToDto).ToList());
    }

    [HttpPost("rules")]
    public async Task<ActionResult<AlertRuleDto>> CreateRule([FromBody] AlertRuleCreateDto dto)
    {
        if (!Enum.TryParse<AlertEventType>(dto.EventType, true, out var eventType))
            return BadRequest(new { error = $"Invalid event type: {dto.EventType}" });
        if (!Enum.TryParse<AlertChannel>(dto.Channel, true, out var channel))
            return BadRequest(new { error = $"Invalid channel: {dto.Channel}" });

        var rule = new AlertRule
        {
            Id = Guid.NewGuid(),
            Name = dto.Name,
            EventType = eventType,
            Channel = channel,
            Threshold = dto.Threshold,
            CooldownMinutes = dto.CooldownMinutes ?? 5,
            Enabled = true,
            CreatedAt = DateTime.UtcNow
        };

        db.AlertRules.Add(rule);
        await AuditHelper.LogAsync(db, hub, HttpContext, "Create", "AlertRule", rule.Id.ToString(), $"Created alert rule '{rule.Name}'");
        await db.SaveChangesAsync();
        return CreatedAtAction(nameof(GetRules), ToDto(rule));
    }

    [HttpPut("rules/{id:guid}")]
    public async Task<ActionResult<AlertRuleDto>> UpdateRule(Guid id, [FromBody] AlertRuleUpdateDto dto)
    {
        var rule = await db.AlertRules.FindAsync(id);
        if (rule is null) return NotFound();

        if (dto.Name is not null && string.IsNullOrWhiteSpace(dto.Name))
            return BadRequest(new { error = "Name must not be empty" });
        AlertEventType? eventType = null;
        if (dto.EventType is not null)
        {
            if (!Enum.TryParse<AlertEventType>(dto.EventType, true, out var et))
                return BadRequest(new { error = $"Invalid event type: {dto.EventType}" });
            eventType = et;
        }
        AlertChannel? channel = null;
        if (dto.Channel is not null)
        {
            if (!Enum.TryParse<AlertChannel>(dto.Channel, true, out var ch))
                return BadRequest(new { error = $"Invalid channel: {dto.Channel}" });
            channel = ch;
        }

        if (dto.Name is not null) rule.Name = dto.Name.Trim();
        if (eventType.HasValue) rule.EventType = eventType.Value;
        if (channel.HasValue) rule.Channel = channel.Value;
        if (dto.ClearThreshold) rule.Threshold = null;
        else if (dto.Threshold.HasValue) rule.Threshold = dto.Threshold;
        if (dto.CooldownMinutes.HasValue) rule.CooldownMinutes = dto.CooldownMinutes.Value;
        if (dto.Enabled.HasValue) rule.Enabled = dto.Enabled.Value;

        await AuditHelper.LogAsync(db, hub, HttpContext, "Update", "AlertRule", rule.Id.ToString(), $"Updated alert rule '{rule.Name}'");
        await db.SaveChangesAsync();
        return Ok(ToDto(rule));
    }

    [HttpDelete("rules/{id:guid}")]
    public async Task<IActionResult> DeleteRule(Guid id)
    {
        var rule = await db.AlertRules.FindAsync(id);
        if (rule is null) return NotFound();
        var ruleName = rule.Name;
        db.AlertRules.Remove(rule);
        await AuditHelper.LogAsync(db, hub, HttpContext, "Delete", "AlertRule", id.ToString(), $"Deleted alert rule '{ruleName}'");
        await db.SaveChangesAsync();
        return NoContent();
    }

    // === Alert channel settings ===

    [HttpGet("settings")]
    public async Task<ActionResult<Dictionary<string, string>>> GetAlertSettings()
    {
        var settings = await db.AppSettings
            .Where(s => s.Key.StartsWith("alert."))
            .ToDictionaryAsync(s => s.Key, s => s.Key.Contains("password") || s.Key.Contains("token") || s.Key.Contains("Token") ? "***" : s.Value);
        return Ok(settings);
    }

    [HttpPut("settings")]
    public async Task<IActionResult> UpdateAlertSettings([FromBody] Dictionary<string, string> settings)
    {
        foreach (var (key, value) in settings)
        {
            if (!key.StartsWith("alert.")) continue;
            if (value == "***") continue; // Skip masked values

            var existing = await db.AppSettings.FindAsync(key);
            if (existing is not null)
                existing.Value = value;
            else
                db.AppSettings.Add(new AppSetting { Key = key, Value = value });
        }

        await db.SaveChangesAsync();
        return NoContent();
    }

    // === Notification history ===

    [HttpGet("notifications")]
    [Authorize(Policy = AuthConstants.ViewerPolicy)]
    public async Task<ActionResult<List<AlertNotificationDto>>> GetNotifications([FromQuery] int limit = 50)
    {
        var notifications = await db.AlertNotifications
            .OrderByDescending(n => n.CreatedAt)
            .Take(Math.Min(limit, 200))
            .Select(n => new AlertNotificationDto(
                n.Id, n.EventType.ToString(), n.Channel.ToString(),
                n.Message, n.Delivered, n.Error, n.CreatedAt))
            .ToListAsync();
        return Ok(notifications);
    }

    // === Test alert ===

    [HttpPost("test")]
    public async Task<IActionResult> TestAlert([FromBody] AlertTestDto dto, [FromServices] AlertService alertService)
    {
        if (!Enum.TryParse<AlertChannel>(dto.Channel, true, out var channel))
            return BadRequest(new { error = $"Invalid channel: {dto.Channel}" });

        try
        {
            await alertService.SendTestAsync(channel);
            return Ok(new { message = $"Test alert sent via {channel}" });
        }
        catch (Exception ex)
        {
            return BadRequest(new { error = ex.Message });
        }
    }

    private static AlertRuleDto ToDto(AlertRule r) => new(
        r.Id, r.Name, r.EventType.ToString(), r.Channel.ToString(),
        r.Threshold, r.CooldownMinutes, r.Enabled, r.CreatedAt);
}

// DTOs
public record AlertRuleDto(Guid Id, string Name, string EventType, string Channel, double? Threshold, int CooldownMinutes, bool Enabled, DateTime CreatedAt);
public record AlertRuleCreateDto(string Name, string EventType, string Channel, double? Threshold, int? CooldownMinutes);
public record AlertRuleUpdateDto(string? Name, string? EventType, string? Channel, double? Threshold, int? CooldownMinutes, bool? Enabled, bool ClearThreshold = false);
public record AlertNotificationDto(long Id, string EventType, string Channel, string Message, bool Delivered, string? Error, DateTime CreatedAt);
public record AlertTestDto(string Channel);
