using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
[Authorize(Policy = AuthConstants.ViewerPolicy)]
public class ConnectionsController(AppDbContext db, DevicePollingService pollingService) : ControllerBase
{
    /// <summary>
    /// Live snapshot of the router connection table, aggregated per client/peer/port/protocol
    /// and enriched with client names, resolved domains, ASN and geo data.
    /// </summary>
    /// <param name="maxIdleSeconds">Drops connections idle for longer than this; 0 keeps idle connections.</param>
    [HttpGet("active")]
    public async Task<ActionResult<IReadOnlyList<ActiveConnectionDto>>> GetActive(
        [FromQuery] string? protocol = null,
        [FromQuery] int? port = null,
        [FromQuery] string? asn = null,
        [FromQuery] string? client = null,
        [FromQuery] double maxIdleSeconds = 5,
        [FromQuery] int limit = 500)
    {
        var connections = pollingService.ActiveConnections;

        var clients = await db.Clients
            .Select(c => new { c.Id, c.MacAddress, c.IpAddress, c.Ipv6Address, c.Hostname, c.DisplayName, c.Icon })
            .ToListAsync();

        var byMac = new Dictionary<string, (long Id, string Name, string Icon)>(StringComparer.OrdinalIgnoreCase);
        var byIp = new Dictionary<string, (long Id, string Name, string Icon)>(StringComparer.OrdinalIgnoreCase);
        foreach (var c in clients)
        {
            var name = c.DisplayName ?? c.Hostname ?? c.MacAddress;
            var entry = (c.Id, name, c.Icon);
            byMac.TryAdd(c.MacAddress, entry);
            if (!string.IsNullOrEmpty(c.IpAddress)) byIp.TryAdd(c.IpAddress, entry);
            if (c.Ipv6Address != null)
                foreach (var ip6 in c.Ipv6Address.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
                    byIp.TryAdd(ip6, entry);
        }

        var result = new List<ActiveConnectionDto>(connections.Count);
        foreach (var conn in connections)
        {
            if (maxIdleSeconds > 0 && (conn.IdleSeconds is null || conn.IdleSeconds > maxIdleSeconds)) continue;
            if (protocol != null && !string.Equals(conn.Protocol, protocol, StringComparison.OrdinalIgnoreCase)) continue;
            if (port != null && conn.Port != port) continue;
            if (asn != null && (conn.AsName == null || !conn.AsName.Contains(asn, StringComparison.OrdinalIgnoreCase))) continue;

            (long Id, string Name, string Icon)? match = null;
            if (conn.ClientMac != null && byMac.TryGetValue(conn.ClientMac, out var m)) match = m;
            else if (byIp.TryGetValue(conn.ClientIp, out var i)) match = i;

            if (client != null)
            {
                var haystack = $"{match?.Name} {conn.ClientIp} {conn.ClientMac}";
                if (!haystack.Contains(client, StringComparison.OrdinalIgnoreCase)) continue;
            }

            result.Add(match is null
                ? conn
                : conn with { ClientName = match.Value.Name, ClientIcon = match.Value.Icon, ClientId = match.Value.Id });
        }

        return Ok(result.Take(Math.Clamp(limit, 1, 2000)).ToList());
    }
}
