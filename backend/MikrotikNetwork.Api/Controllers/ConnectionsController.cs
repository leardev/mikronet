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
public class ConnectionsController(AppDbContext db, DevicePollingService pollingService, Services.Ids.IdsService ids) : ControllerBase
{
    /// <summary>
    /// Live snapshot of the router connection table, aggregated per client/peer/port/protocol
    /// and enriched with client names, resolved domains, ASN and geo data. Every connection the
    /// router still tracks is returned, whether or not it is currently transferring data.
    /// </summary>
    /// <param name="maxClosedSeconds">How long a connection stays listed after the router drops it; 0 hides closed connections.</param>
    /// <param name="activeOnly">Only return connections that transferred data during the last poll.</param>
    /// <param name="client">Comma-separated list of clients to keep: each entry is matched as an exact MAC or IP, or as a substring of the client name.</param>
    [HttpGet("active")]
    public async Task<ActionResult<IReadOnlyList<ActiveConnectionDto>>> GetActive(
        [FromQuery] string? protocol = null,
        [FromQuery] int? port = null,
        [FromQuery] string? asn = null,
        [FromQuery] string? client = null,
        [FromQuery] double maxClosedSeconds = 30,
        [FromQuery] bool activeOnly = false,
        [FromQuery] int limit = 500)
    {
        var connections = pollingService.ActiveConnections;
        var clientTokens = client?.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries) ?? [];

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
            if (!conn.IsOpen && (maxClosedSeconds <= 0 || conn.ClosedSeconds is null || conn.ClosedSeconds > maxClosedSeconds)) continue;
            if (activeOnly && !conn.IsActive) continue;
            if (protocol != null && !string.Equals(conn.Protocol, protocol, StringComparison.OrdinalIgnoreCase)) continue;
            if (port != null && conn.Port != port) continue;
            if (asn != null && (conn.AsName == null || !conn.AsName.Contains(asn, StringComparison.OrdinalIgnoreCase))) continue;

            (long Id, string Name, string Icon)? match = null;
            if (conn.ClientMac != null && byMac.TryGetValue(conn.ClientMac, out var m)) match = m;
            else if (byIp.TryGetValue(conn.ClientIp, out var i)) match = i;

            if (clientTokens.Length > 0 && !MatchesAnyClient(conn, match?.Name, clientTokens)) continue;

            result.Add(match is null
                ? conn
                : conn with { ClientName = match.Value.Name, ClientIcon = match.Value.Icon, ClientId = match.Value.Id });
        }

        // The cap must drop the least interesting flows rather than an arbitrary slice: an unsorted
        // truncation makes rows appear and vanish between polls for no visible reason. Flows an IDS
        // rule flagged always stay — scans are zero-rate and would otherwise be cut first.
        var cap = Math.Clamp(limit, 1, 2000);
        var flagged = ids.GetLiveFlowIds();
        var evidence = result.Where(c => flagged.Contains(c.Id)).Take(cap).ToList();
        var rest = result
            .Where(c => !flagged.Contains(c.Id))
            .OrderByDescending(c => c.TxRate + c.RxRate)
            .ThenByDescending(c => c.TotalBytes)
            .Take(cap - evidence.Count);
        return Ok(evidence.Concat(rest)
            .OrderByDescending(c => c.TxRate + c.RxRate)
            .ThenByDescending(c => c.TotalBytes)
            .ToList());
    }

    private static bool MatchesAnyClient(ActiveConnectionDto conn, string? name, string[] tokens)
    {
        foreach (var token in tokens)
        {
            if (conn.ClientMac != null && string.Equals(conn.ClientMac, token, StringComparison.OrdinalIgnoreCase)) return true;
            if (string.Equals(conn.ClientIp, token, StringComparison.OrdinalIgnoreCase)) return true;
            if (name != null && name.Contains(token, StringComparison.OrdinalIgnoreCase)) return true;
        }
        return false;
    }
}
