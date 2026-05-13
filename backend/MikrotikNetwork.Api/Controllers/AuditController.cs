using System.Security.Claims;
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
public class AuditController(AppDbContext db) : ControllerBase
{
    [HttpGet]
    public async Task<ActionResult<AuditPageDto>> GetAuditLog(
        [FromQuery] int page = 1,
        [FromQuery] int pageSize = 50,
        [FromQuery] string? action = null,
        [FromQuery] string? entityType = null)
    {
        var query = db.AuditLogEntries.AsQueryable();

        if (!string.IsNullOrEmpty(action))
            query = query.Where(a => a.Action == action);
        if (!string.IsNullOrEmpty(entityType))
            query = query.Where(a => a.EntityType == entityType);

        var total = await query.CountAsync();
        var entries = await query
            .OrderByDescending(a => a.Timestamp)
            .Skip((page - 1) * pageSize)
            .Take(Math.Min(pageSize, 100))
            .Select(a => new AuditEntryDto(
                a.Id, a.Username, a.Action, a.EntityType,
                a.EntityId, a.Details, a.IpAddress, a.Timestamp))
            .ToListAsync();

        return Ok(new AuditPageDto(entries, total, page, pageSize));
    }
}

/// <summary>
/// Helper to log audit events from controllers and services.
/// </summary>
public static class AuditHelper
{
    public static async Task LogAsync(AppDbContext db, IHubContext<NetworkHub> hub, HttpContext? httpContext,
        string action, string entityType, string? entityId = null, string? details = null)
    {
        var username = httpContext?.User.FindFirst(ClaimTypes.Name)?.Value
            ?? httpContext?.User.FindFirst("preferred_username")?.Value;
        var ip = httpContext?.Connection.RemoteIpAddress?.ToString();

        db.AuditLogEntries.Add(new AuditLogEntry
        {
            Username = username,
            Action = action,
            EntityType = entityType,
            EntityId = entityId,
            Details = details,
            IpAddress = ip,
            Timestamp = DateTime.UtcNow
        });

        await hub.AuditEvent(action, entityType, username);
    }
}

public record AuditEntryDto(long Id, string? Username, string Action, string EntityType, string? EntityId, string? Details, string? IpAddress, DateTime Timestamp);
public record AuditPageDto(List<AuditEntryDto> Entries, int Total, int Page, int PageSize);
