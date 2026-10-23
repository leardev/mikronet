using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
[Authorize(Policy = AuthConstants.ViewerPolicy)]
public class ClientsController(AppDbContext db, ClientDirectory clientDirectory) : ControllerBase
{
    /// <summary>Available device icon names for client assignment.</summary>
    private static readonly string[] AvailableIcons =
    [
        "laptop", "desktop", "phone", "tablet", "tv", "speaker",
        "camera", "printer", "console", "server", "router", "switch",
        "ap", "iot", "thermostat", "doorbell", "light", "plug",
        "watch", "headphones", "nas", "unknown"
    ];

    [HttpGet]
    public async Task<ActionResult<IReadOnlyList<ClientDto>>> GetAll([FromQuery] string? search = null, [FromQuery] string? source = null)
    {
        var query = db.Clients.AsNoTracking();

        if (!string.IsNullOrWhiteSpace(source))
            query = query.Where(c => c.Source == source);

        if (!string.IsNullOrWhiteSpace(search))
        {
            var term = search.Trim().ToLower();
            query = query.Where(c =>
                (c.IpAddress != null && c.IpAddress.ToLower().Contains(term)) ||
                (c.Ipv6Address != null && c.Ipv6Address.ToLower().Contains(term)) ||
                c.MacAddress.ToLower().Contains(term) ||
                (c.Hostname != null && c.Hostname.ToLower().Contains(term)) ||
                (c.DisplayName != null && c.DisplayName.ToLower().Contains(term)) ||
                (c.MacVendor != null && c.MacVendor.ToLower().Contains(term)) ||
                (c.DhcpVendorClass != null && c.DhcpVendorClass.ToLower().Contains(term)));
        }

        var clients = (await query
            .OrderByDescending(c => c.LastSeenAt)
            .ToListAsync())
            .Select(ToDto)
            .ToList();

        return Ok(clients);
    }

    [HttpGet("{id:long}")]
    public async Task<ActionResult<ClientDto>> GetById(long id)
    {
        var c = await db.Clients.FindAsync(id);
        if (c is null) return NotFound();

        return Ok(ToDto(c));
    }

    [HttpPut("{id:long}")]
    public async Task<ActionResult<ClientDto>> Update(long id, [FromBody] ClientUpdateDto dto)
    {
        var c = await db.Clients.FindAsync(id);
        if (c is null) return NotFound();

        if (dto.DisplayName is not null) c.DisplayName = dto.DisplayName;
        if (dto.Icon is not null)
        {
            if (!AvailableIcons.Contains(dto.Icon))
                return BadRequest(new { error = $"Invalid icon. Must be one of: {string.Join(", ", AvailableIcons)}" });
            c.Icon = dto.Icon;
        }

        await db.SaveChangesAsync();
        // A rename must show on every page now, not after the directory's next scheduled refresh
        clientDirectory.Invalidate();

        return Ok(ToDto(c));
    }

    private static ClientDto ToDto(Client c) => new(
        c.Id, c.MacAddress, c.IpAddress, c.Ipv6Address, c.Hostname, c.DisplayName,
        c.Icon, c.MacVendor, c.DhcpVendorClass, IsRandomizedMac(c.MacAddress), c.Source, c.Interface,
        c.IsWired, c.WifiTechnology, c.WifiChannel, c.LinkSpeedMbps,
        c.Rssi, c.Signal, c.IsConnected, c.TxRate, c.RxRate, c.TxBytes, c.RxBytes,
        c.UptimeSeconds, c.FirstSeenAt, c.LastSeenAt
    );

    /// <summary>
    /// A locally-administered MAC we did not invent ourselves. The poller's placeholders for
    /// IP-only clients ("02:00:…") and routers without a MAC ("02:FF:…") are excluded.
    /// </summary>
    internal static bool IsRandomizedMac(string mac) =>
        MacVendorService.IsLocallyAdministered(mac) && !ClientDirectorySnapshot.IsPlaceholderMac(mac);

    [HttpGet("icons")]
    public ActionResult<string[]> GetIcons() => Ok(AvailableIcons);

    [HttpGet("{id:long}/sessions")]
    public async Task<ActionResult<IReadOnlyList<ClientSessionDto>>> GetSessions(long id, [FromQuery] int limit = 50)
    {
        var client = await db.Clients.FindAsync(id);
        if (client is null) return NotFound();

        var sessions = await db.ClientSessions
            .Where(s => s.ClientId == id)
            .OrderByDescending(s => s.ConnectedAt)
            .Take(Math.Clamp(limit, 1, 200))
            .Select(s => new ClientSessionDto(
                s.Id, s.ClientId, s.ConnectedAt, s.DisconnectedAt,
                s.TxBytes, s.RxBytes, s.IpAddress, s.Interface,
                s.Signal, s.WifiChannel, s.Hostname
            ))
            .ToListAsync();

        return Ok(sessions);
    }

    /// <summary>Delete all clients, allowing them to be re-discovered from scratch.</summary>
    [HttpDelete]
    public async Task<ActionResult<object>> ResetAll()
    {
        var count = await db.Clients.ExecuteDeleteAsync();
        clientDirectory.Invalidate();
        return Ok(new { deleted = count });
    }
}
