using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
public class TrafficController(AppDbContext db) : ControllerBase
{
    [HttpGet("applications")]
    public async Task<ActionResult<TrafficSummaryDto>> GetByApplication([FromQuery] int hours = 24, [FromQuery] Guid? deviceId = null)
    {
        var since = DateTime.UtcNow.AddHours(-hours);

        var query = db.TrafficEntries.Where(t => t.Timestamp >= since);
        if (deviceId.HasValue)
            query = query.Where(t => t.DeviceId == deviceId.Value);

        var grouped = await query
            .GroupBy(t => t.Application)
            .Select(g => new
            {
                Application = g.Key,
                TxBytes = g.Sum(t => t.TxBytes),
                RxBytes = g.Sum(t => t.RxBytes)
            })
            .OrderByDescending(g => g.TxBytes + g.RxBytes)
            .ToListAsync();

        var totalTx = grouped.Sum(g => g.TxBytes);
        var totalRx = grouped.Sum(g => g.RxBytes);
        var grandTotal = totalTx + totalRx;

        // Fetch top destinations per application (top 5 each)
        var appNames = grouped.Select(g => g.Application).ToList();
        var destQuery = await query
            .Where(t => appNames.Contains(t.Application))
            .GroupBy(t => new { t.Application, t.DestinationDomain, t.DestinationIp, t.DestinationAsn })
            .Select(g => new
            {
                g.Key.Application,
                Domain = g.Key.DestinationDomain,
                Ip = g.Key.DestinationIp,
                Asn = g.Key.DestinationAsn,
                TxBytes = g.Sum(t => t.TxBytes),
                RxBytes = g.Sum(t => t.RxBytes)
            })
            .ToListAsync();

        var destByApp = destQuery
            .GroupBy(d => d.Application)
            .ToDictionary(
                g => g.Key,
                g => g.OrderByDescending(d => d.TxBytes + d.RxBytes)
                    .Take(5)
                    .Select(d => new TrafficDestinationDto(d.Domain, d.Ip, d.Asn, d.TxBytes, d.RxBytes, d.TxBytes + d.RxBytes))
                    .ToList() as IReadOnlyList<TrafficDestinationDto>
            );

        var apps = grouped.Select(g => new TrafficByApplicationDto(
            g.Application,
            g.TxBytes,
            g.RxBytes,
            g.TxBytes + g.RxBytes,
            grandTotal > 0 ? Math.Round((double)(g.TxBytes + g.RxBytes) / grandTotal * 100, 1) : 0,
            destByApp.GetValueOrDefault(g.Application)
        )).ToList();

        return Ok(new TrafficSummaryDto(totalTx, totalRx, apps));
    }

    [HttpGet("applications/{appName}/destinations")]
    public async Task<ActionResult<IReadOnlyList<TrafficDestinationDto>>> GetDestinationsByApplication(string appName, [FromQuery] int hours = 24)
    {
        var since = DateTime.UtcNow.AddHours(-hours);

        var grouped = await db.TrafficEntries
            .Where(t => t.Timestamp >= since && t.Application == appName)
            .GroupBy(t => new { t.DestinationDomain, t.DestinationIp, t.DestinationAsn })
            .Select(g => new
            {
                Domain = g.Key.DestinationDomain,
                Ip = g.Key.DestinationIp,
                Asn = g.Key.DestinationAsn,
                TxBytes = g.Sum(t => t.TxBytes),
                RxBytes = g.Sum(t => t.RxBytes)
            })
            .OrderByDescending(g => g.TxBytes + g.RxBytes)
            .Take(50)
            .ToListAsync();

        var result = grouped.Select(g => new TrafficDestinationDto(
            g.Domain, g.Ip, g.Asn, g.TxBytes, g.RxBytes, g.TxBytes + g.RxBytes
        )).ToList();

        return Ok(result);
    }

    [HttpGet("applications/{appName}/clients")]
    public async Task<ActionResult<IReadOnlyList<TrafficByClientDto>>> GetClientsByApplication(string appName, [FromQuery] int hours = 24)
    {
        var since = DateTime.UtcNow.AddHours(-hours);

        var grouped = await db.TrafficEntries
            .Where(t => t.Timestamp >= since && t.Application == appName && t.SourceIp != null)
            .GroupBy(t => t.SourceIp!)
            .Select(g => new
            {
                SourceIp = g.Key,
                TxBytes = g.Sum(t => t.TxBytes),
                RxBytes = g.Sum(t => t.RxBytes)
            })
            .OrderByDescending(g => g.TxBytes + g.RxBytes)
            .ToListAsync();

        // Resolve hostnames from Client table
        var ips = grouped.Select(g => g.SourceIp).ToList();
        var clients = await db.Clients
            .Where(c => c.IpAddress != null && ips.Contains(c.IpAddress))
            .ToDictionaryAsync(c => c.IpAddress!, c => c.DisplayName ?? c.Hostname);

        var result = grouped.Select(g => new TrafficByClientDto(
            g.SourceIp,
            clients.GetValueOrDefault(g.SourceIp),
            g.TxBytes,
            g.RxBytes
        )).ToList();

        return Ok(result);
    }

    [HttpGet("clients/{clientId:long}/applications")]
    public async Task<ActionResult<ClientTrafficSummaryDto>> GetApplicationsByClient(long clientId, [FromQuery] int hours = 24)
    {
        var client = await db.Clients.FindAsync(clientId);
        if (client == null) return NotFound();
        if (client.IpAddress == null) return Ok(new ClientTrafficSummaryDto(0, 0, [], []));

        var since = DateTime.UtcNow.AddHours(-hours);

        // Collect all IPs for this client (IPv4 + optional IPv6)
        var clientIps = new List<string> { client.IpAddress };
        if (!string.IsNullOrEmpty(client.Ipv6Address))
            clientIps.Add(client.Ipv6Address);

        var grouped = await db.TrafficEntries
            .Where(t => t.Timestamp >= since && clientIps.Contains(t.SourceIp))
            .GroupBy(t => t.Application)
            .Select(g => new
            {
                Application = g.Key,
                TxBytes = g.Sum(t => t.TxBytes),
                RxBytes = g.Sum(t => t.RxBytes)
            })
            .OrderByDescending(g => g.TxBytes + g.RxBytes)
            .ToListAsync();

        var totalTx = grouped.Sum(g => g.TxBytes);
        var totalRx = grouped.Sum(g => g.RxBytes);
        var grandTotal = totalTx + totalRx;

        // Fetch top destinations per application for this client
        var appNames = grouped.Select(g => g.Application).ToList();
        var destQuery = await db.TrafficEntries
            .Where(t => t.Timestamp >= since && clientIps.Contains(t.SourceIp) && appNames.Contains(t.Application))
            .GroupBy(t => new { t.Application, t.DestinationDomain, t.DestinationIp, t.DestinationAsn })
            .Select(g => new
            {
                g.Key.Application,
                Domain = g.Key.DestinationDomain,
                Ip = g.Key.DestinationIp,
                Asn = g.Key.DestinationAsn,
                TxBytes = g.Sum(t => t.TxBytes),
                RxBytes = g.Sum(t => t.RxBytes)
            })
            .ToListAsync();

        var destByApp = destQuery
            .GroupBy(d => d.Application)
            .ToDictionary(
                g => g.Key,
                g => g.OrderByDescending(d => d.TxBytes + d.RxBytes)
                    .Take(5)
                    .Select(d => new TrafficDestinationDto(d.Domain, d.Ip, d.Asn, d.TxBytes, d.RxBytes, d.TxBytes + d.RxBytes))
                    .ToList() as IReadOnlyList<TrafficDestinationDto>
            );

        var apps = grouped.Select(g => new ClientTrafficByAppDto(
            g.Application,
            g.TxBytes,
            g.RxBytes,
            g.TxBytes + g.RxBytes,
            grandTotal > 0 ? Math.Round((double)(g.TxBytes + g.RxBytes) / grandTotal * 100, 1) : 0,
            destByApp.GetValueOrDefault(g.Application)
        )).ToList();

        // Flat top destinations across all apps (for the "per IP" view in the detail panel)
        var topDestinations = destQuery
            .GroupBy(d => new { d.Domain, d.Ip })
            .Select(g => new TrafficDestinationDto(
                g.Key.Domain,
                g.Key.Ip,
                g.FirstOrDefault()?.Asn,
                g.Sum(d => d.TxBytes),
                g.Sum(d => d.RxBytes),
                g.Sum(d => d.TxBytes + d.RxBytes)))
            .OrderByDescending(d => d.TotalBytes)
            .Take(15)
            .ToList();

        return Ok(new ClientTrafficSummaryDto(totalTx, totalRx, apps, topDestinations));
    }

    [HttpGet("geo/{countryCode}")]
    public async Task<ActionResult<GeoCountryDetailDto>> GetGeoCountryDetail(string countryCode, [FromQuery] int hours = 24)
    {
        if (countryCode.Length != 2) return BadRequest();
        countryCode = countryCode.ToUpperInvariant();
        var since = DateTime.UtcNow.AddHours(-hours);

        var entries = db.TrafficEntries.Where(t => t.Timestamp >= since && t.DestinationCountry == countryCode);

        // Aggregate summary
        var totalTx = await entries.SumAsync(t => t.TxBytes);
        var totalRx = await entries.SumAsync(t => t.RxBytes);
        var connCount = await entries.LongCountAsync();
        var grandTotal = totalTx + totalRx;

        // Country name from GeoTrafficSummaries
        var countryName = await db.GeoTrafficSummaries
            .Where(g => g.CountryCode == countryCode && g.CountryName != null)
            .Select(g => g.CountryName)
            .FirstOrDefaultAsync();

        // Top applications
        var topApps = await entries
            .GroupBy(t => t.Application)
            .Select(g => new { App = g.Key, Tx = g.Sum(t => t.TxBytes), Rx = g.Sum(t => t.RxBytes) })
            .OrderByDescending(g => g.Tx + g.Rx)
            .Take(10)
            .ToListAsync();

        var appDtos = topApps.Select(a => new GeoCountryApplicationDto(
            a.App, a.Tx, a.Rx, a.Tx + a.Rx,
            grandTotal > 0 ? Math.Round((double)(a.Tx + a.Rx) / grandTotal * 100, 1) : 0
        )).ToList();

        // Top protocols (protocol + port)
        var topProtos = await entries
            .GroupBy(t => new { t.Protocol, t.Port })
            .Select(g => new { g.Key.Protocol, g.Key.Port, Tx = g.Sum(t => t.TxBytes), Rx = g.Sum(t => t.RxBytes) })
            .OrderByDescending(g => g.Tx + g.Rx)
            .Take(10)
            .ToListAsync();

        var protoDtos = topProtos.Select(p => new GeoCountryProtocolDto(
            p.Protocol, p.Port, p.Tx, p.Rx, p.Tx + p.Rx
        )).ToList();

        // Top destinations (domain/IP)
        var topDests = await entries
            .GroupBy(t => new { t.DestinationDomain, t.DestinationIp, t.DestinationAsn })
            .Select(g => new { g.Key.DestinationDomain, g.Key.DestinationIp, g.Key.DestinationAsn, Tx = g.Sum(t => t.TxBytes), Rx = g.Sum(t => t.RxBytes) })
            .OrderByDescending(g => g.Tx + g.Rx)
            .Take(10)
            .ToListAsync();

        var destDtos = topDests.Select(d => new TrafficDestinationDto(
            d.DestinationDomain, d.DestinationIp, d.DestinationAsn, d.Tx, d.Rx, d.Tx + d.Rx
        )).ToList();

        return Ok(new GeoCountryDetailDto(
            countryCode, countryName, totalTx, totalRx, connCount,
            appDtos, protoDtos, destDtos
        ));
    }

    [HttpGet("geo")]
    public async Task<ActionResult<IReadOnlyList<GeoTrafficCountryDto>>> GetGeoTraffic([FromQuery] int hours = 24)
    {
        var since = DateTime.UtcNow.AddHours(-hours);

        var raw = await db.GeoTrafficSummaries
            .Where(g => g.BucketTime >= since)
            .Select(g => new { g.CountryCode, g.CountryName, g.TxBytes, g.RxBytes, g.ConnectionCount })
            .ToListAsync();

        var result = raw
            .GroupBy(g => g.CountryCode)
            .Select(g => new GeoTrafficCountryDto(
                g.Key,
                g.First().CountryName,
                g.Sum(x => x.TxBytes),
                g.Sum(x => x.RxBytes),
                g.Sum(x => x.ConnectionCount)
            ))
            .OrderByDescending(g => g.TxBytes + g.RxBytes)
            .ToList();

        return Ok(result);
    }
}
