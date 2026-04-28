using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
public class TrafficController(AppDbContext db, DevicePollingService pollingService) : ControllerBase
{
    [HttpGet("applications")]
    public async Task<ActionResult<TrafficSummaryDto>> GetByApplication([FromQuery] double hours = 24, [FromQuery] Guid? deviceId = null)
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
            .GroupBy(t => new { t.Application, t.DestinationDomain, t.DestinationIp, t.DestinationAsn, t.Port })
            .Select(g => new
            {
                g.Key.Application,
                Domain = g.Key.DestinationDomain,
                Ip = g.Key.DestinationIp,
                Asn = g.Key.DestinationAsn,
                g.Key.Port,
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
                    .Select(d => new TrafficDestinationDto(d.Domain, d.Ip, d.Asn, d.Port, d.TxBytes, d.RxBytes, d.TxBytes + d.RxBytes))
                    .ToList() as IReadOnlyList<TrafficDestinationDto>
            );

        // Merge "TCP/<port>" → "TCP" and "UDP/<port>" → "UDP" with port breakdown
        var merged = MergeUnclassifiedProtocols(grouped.Select(g => new TrafficByApplicationDto(
            g.Application,
            g.TxBytes,
            g.RxBytes,
            g.TxBytes + g.RxBytes,
            0, // recalculated below
            destByApp.GetValueOrDefault(g.Application)
        )).ToList(), destByApp);

        // Recalculate percentages after merge
        var apps = merged.Select(a => a with
        {
            Percentage = grandTotal > 0 ? Math.Round((double)a.TotalBytes / grandTotal * 100, 1) : 0
        }).OrderByDescending(a => a.TotalBytes).ToList();

        return Ok(new TrafficSummaryDto(totalTx, totalRx, apps));
    }

    /// <summary>
    /// Merges applications like "TCP/40800", "TCP/12345" into a single "TCP" entry, 
    /// and "UDP/5101" into "UDP", with a PortBreakdown list.
    /// </summary>
    private static List<TrafficByApplicationDto> MergeUnclassifiedProtocols(
        List<TrafficByApplicationDto> apps,
        Dictionary<string, IReadOnlyList<TrafficDestinationDto>> destByApp)
    {
        var result = new List<TrafficByApplicationDto>();
        // Group entries: "TCP/<port>" → "TCP", "UDP/<port>" → "UDP"
        var tcpPorts = new List<(int Port, TrafficByApplicationDto App)>();
        var udpPorts = new List<(int Port, TrafficByApplicationDto App)>();
        TrafficByApplicationDto? existingTcp = null;
        TrafficByApplicationDto? existingUdp = null;

        foreach (var app in apps)
        {
            if (app.Application.StartsWith("TCP/", StringComparison.Ordinal) &&
                int.TryParse(app.Application.AsSpan(4), out var tcpPort))
            {
                tcpPorts.Add((tcpPort, app));
            }
            else if (app.Application.StartsWith("UDP/", StringComparison.Ordinal) &&
                     int.TryParse(app.Application.AsSpan(4), out var udpPort))
            {
                udpPorts.Add((udpPort, app));
            }
            else if (app.Application == "TCP")
            {
                existingTcp = app;
            }
            else if (app.Application == "UDP")
            {
                existingUdp = app;
            }
            else
            {
                result.Add(app);
            }
        }

        if (tcpPorts.Count > 0 || existingTcp != null)
        {
            var tx = tcpPorts.Sum(p => p.App.TxBytes) + (existingTcp?.TxBytes ?? 0);
            var rx = tcpPorts.Sum(p => p.App.RxBytes) + (existingTcp?.RxBytes ?? 0);
            var portBreakdown = tcpPorts
                .OrderByDescending(p => p.App.TotalBytes)
                .Select(p => new TrafficPortBreakdownDto(p.Port, p.App.TxBytes, p.App.RxBytes, p.App.TotalBytes))
                .ToList();
            // Merge destinations from all TCP/* entries
            var allDests = tcpPorts
                .SelectMany(p => destByApp.GetValueOrDefault(p.App.Application) ?? [])
                .Concat(destByApp.GetValueOrDefault("TCP") ?? [])
                .GroupBy(d => new { d.Domain, d.Ip, d.Asn })
                .Select(g => new TrafficDestinationDto(g.Key.Domain, g.Key.Ip, g.Key.Asn, g.First().Port, g.Sum(x => x.TxBytes), g.Sum(x => x.RxBytes), g.Sum(x => x.TotalBytes)))
                .OrderByDescending(d => d.TotalBytes)
                .Take(5)
                .ToList();
            result.Add(new TrafficByApplicationDto("TCP", tx, rx, tx + rx, 0, allDests, portBreakdown));
        }

        if (udpPorts.Count > 0 || existingUdp != null)
        {
            var tx = udpPorts.Sum(p => p.App.TxBytes) + (existingUdp?.TxBytes ?? 0);
            var rx = udpPorts.Sum(p => p.App.RxBytes) + (existingUdp?.RxBytes ?? 0);
            var portBreakdown = udpPorts
                .OrderByDescending(p => p.App.TotalBytes)
                .Select(p => new TrafficPortBreakdownDto(p.Port, p.App.TxBytes, p.App.RxBytes, p.App.TotalBytes))
                .ToList();
            var allDests = udpPorts
                .SelectMany(p => destByApp.GetValueOrDefault(p.App.Application) ?? [])
                .Concat(destByApp.GetValueOrDefault("UDP") ?? [])
                .GroupBy(d => new { d.Domain, d.Ip, d.Asn })
                .Select(g => new TrafficDestinationDto(g.Key.Domain, g.Key.Ip, g.Key.Asn, g.First().Port, g.Sum(x => x.TxBytes), g.Sum(x => x.RxBytes), g.Sum(x => x.TotalBytes)))
                .OrderByDescending(d => d.TotalBytes)
                .Take(5)
                .ToList();
            result.Add(new TrafficByApplicationDto("UDP", tx, rx, tx + rx, 0, allDests, portBreakdown));
        }

        return result;
    }

    [HttpGet("search")]
    public async Task<ActionResult<TrafficSearchResultDto>> SearchTraffic([FromQuery] string q, [FromQuery] double hours = 24)
    {
        if (string.IsNullOrWhiteSpace(q) || q.Length < 2)
            return Ok(new TrafficSearchResultDto([]));

        var since = DateTime.UtcNow.AddHours(-hours);
        var term = q.Trim().ToLower();

        // Search across applications, domains, IPs, ASNs
        var matchingEntries = db.TrafficEntries
            .Where(t => t.Timestamp >= since && (
                (t.Application != null && t.Application.ToLower().Contains(term)) ||
                (t.DestinationDomain != null && t.DestinationDomain.ToLower().Contains(term)) ||
                (t.DestinationIp != null && t.DestinationIp.ToLower().Contains(term)) ||
                (t.DestinationAsn != null && t.DestinationAsn.ToLower().Contains(term)) ||
                (t.SourceIp != null && t.SourceIp.ToLower().Contains(term))
            ));

        // Group by application to show which services matched
        var byApp = await matchingEntries
            .GroupBy(t => t.Application)
            .Select(g => new
            {
                Application = g.Key,
                TxBytes = g.Sum(t => t.TxBytes),
                RxBytes = g.Sum(t => t.RxBytes)
            })
            .OrderByDescending(g => g.TxBytes + g.RxBytes)
            .Take(20)
            .ToListAsync();

        var grandTotal = byApp.Sum(a => a.TxBytes + a.RxBytes);

        // Get clients per matched application
        var appNames = byApp.Select(a => a.Application).ToList();
        var clientData = await matchingEntries
            .Where(t => t.SourceIp != null)
            .GroupBy(t => new { t.Application, t.SourceIp })
            .Select(g => new
            {
                Application = g.Key.Application,
                SourceIp = g.Key.SourceIp!,
                TxBytes = g.Sum(t => t.TxBytes),
                RxBytes = g.Sum(t => t.RxBytes)
            })
            .ToListAsync();

        // Resolve client hostnames
        var allIps = clientData.Select(c => c.SourceIp).Distinct().ToHashSet(StringComparer.OrdinalIgnoreCase);
        var clientLookup = await db.Clients
            .Where(c => c.IpAddress != null || c.Ipv6Address != null)
            .Select(c => new { c.IpAddress, c.Ipv6Address, Name = c.DisplayName ?? c.Hostname })
            .ToListAsync();
        var ipToName = new Dictionary<string, string?>(StringComparer.OrdinalIgnoreCase);
        foreach (var c in clientLookup)
        {
            if (c.IpAddress != null && allIps.Contains(c.IpAddress))
                ipToName.TryAdd(c.IpAddress, c.Name);
            if (c.Ipv6Address != null)
                foreach (var ip6 in c.Ipv6Address.Split(',', StringSplitOptions.RemoveEmptyEntries))
                    if (allIps.Contains(ip6))
                        ipToName.TryAdd(ip6, c.Name);
        }

        var clientsByApp = clientData
            .GroupBy(c => c.Application)
            .ToDictionary(
                g => g.Key,
                g => g.OrderByDescending(c => c.TxBytes + c.RxBytes)
                    .Take(10)
                    .Select(c => new TrafficByClientDto(c.SourceIp, ipToName.GetValueOrDefault(c.SourceIp), c.TxBytes, c.RxBytes))
                    .ToList() as IReadOnlyList<TrafficByClientDto>
            );

        // Top destinations per matched application
        var destData = await matchingEntries
            .GroupBy(t => new { t.Application, t.DestinationDomain, t.DestinationIp, t.DestinationAsn, t.Port })
            .Select(g => new
            {
                Application = g.Key.Application,
                Domain = g.Key.DestinationDomain,
                Ip = g.Key.DestinationIp,
                Asn = g.Key.DestinationAsn,
                Port = g.Key.Port,
                TxBytes = g.Sum(t => t.TxBytes),
                RxBytes = g.Sum(t => t.RxBytes)
            })
            .ToListAsync();

        var destsByApp = destData
            .GroupBy(d => d.Application)
            .ToDictionary(
                g => g.Key,
                g => g.OrderByDescending(d => d.TxBytes + d.RxBytes)
                    .Take(5)
                    .Select(d => new TrafficDestinationDto(d.Domain, d.Ip, d.Asn, d.Port, d.TxBytes, d.RxBytes, d.TxBytes + d.RxBytes))
                    .ToList() as IReadOnlyList<TrafficDestinationDto>
            );

        var results = byApp.Select(a => new TrafficSearchAppDto(
            a.Application,
            a.TxBytes,
            a.RxBytes,
            a.TxBytes + a.RxBytes,
            grandTotal > 0 ? Math.Round((double)(a.TxBytes + a.RxBytes) / grandTotal * 100, 1) : 0,
            destsByApp.GetValueOrDefault(a.Application) ?? [],
            clientsByApp.GetValueOrDefault(a.Application) ?? []
        )).ToList();

        return Ok(new TrafficSearchResultDto(results));
    }

    [HttpGet("applications/destinations/{*appName}")]
    public async Task<ActionResult<IReadOnlyList<TrafficDestinationDto>>> GetDestinationsByApplication(string appName, [FromQuery] double hours = 24)
    {
        var since = DateTime.UtcNow.AddHours(-hours);

        var baseQuery = db.TrafficEntries.Where(t => t.Timestamp >= since);
        baseQuery = FilterByMergedApp(baseQuery, appName);

        var grouped = await baseQuery
            .GroupBy(t => new { t.DestinationDomain, t.DestinationIp, t.DestinationAsn, t.Port })
            .Select(g => new
            {
                Domain = g.Key.DestinationDomain,
                Ip = g.Key.DestinationIp,
                Asn = g.Key.DestinationAsn,
                Port = g.Key.Port,
                TxBytes = g.Sum(t => t.TxBytes),
                RxBytes = g.Sum(t => t.RxBytes)
            })
            .OrderByDescending(g => g.TxBytes + g.RxBytes)
            .Take(50)
            .ToListAsync();

        var result = grouped.Select(g => new TrafficDestinationDto(
            g.Domain, g.Ip, g.Asn, g.Port, g.TxBytes, g.RxBytes, g.TxBytes + g.RxBytes
        )).ToList();

        return Ok(result);
    }

    [HttpGet("applications/clients/{*appName}")]
    public async Task<ActionResult<IReadOnlyList<TrafficByClientDto>>> GetClientsByApplication(string appName, [FromQuery] double hours = 24)
    {
        var since = DateTime.UtcNow.AddHours(-hours);

        var baseQuery = db.TrafficEntries.Where(t => t.Timestamp >= since && t.SourceIp != null);
        baseQuery = FilterByMergedApp(baseQuery, appName);

        var grouped = await baseQuery
            .GroupBy(t => t.SourceIp!)
            .Select(g => new
            {
                SourceIp = g.Key,
                TxBytes = g.Sum(t => t.TxBytes),
                RxBytes = g.Sum(t => t.RxBytes)
            })
            .OrderByDescending(g => g.TxBytes + g.RxBytes)
            .ToListAsync();

        // Resolve hostnames from Client table (IPv4 + all IPv6 addresses including privacy extensions)
        var ips = grouped.Select(g => g.SourceIp).ToHashSet(StringComparer.OrdinalIgnoreCase);
        var allClients = await db.Clients
            .Where(c => c.IpAddress != null || c.Ipv6Address != null)
            .Select(c => new { c.IpAddress, c.Ipv6Address, Name = c.DisplayName ?? c.Hostname })
            .ToListAsync();
        var clients = new Dictionary<string, string?>(StringComparer.OrdinalIgnoreCase);
        foreach (var c in allClients)
        {
            if (c.IpAddress != null && ips.Contains(c.IpAddress))
                clients.TryAdd(c.IpAddress, c.Name);
            if (c.Ipv6Address != null)
                foreach (var ip6 in c.Ipv6Address.Split(',', StringSplitOptions.RemoveEmptyEntries))
                    if (ips.Contains(ip6))
                        clients.TryAdd(ip6, c.Name);
        }

        var result = grouped.Select(g => new TrafficByClientDto(
            g.SourceIp,
            clients.GetValueOrDefault(g.SourceIp),
            g.TxBytes,
            g.RxBytes
        )).ToList();

        return Ok(result);
    }

    [HttpGet("clients/{clientId:long}/applications")]
    public async Task<ActionResult<ClientTrafficSummaryDto>> GetApplicationsByClient(long clientId, [FromQuery] double hours = 24)
    {
        var client = await db.Clients.FindAsync(clientId);
        if (client == null) return NotFound();
        if (client.IpAddress == null) return Ok(new ClientTrafficSummaryDto(0, 0, [], []));

        var since = DateTime.UtcNow.AddHours(-hours);

        // Collect all IPs for this client (IPv4 + all individual IPv6 addresses)
        var clientIps = new List<string> { client.IpAddress };
        if (!string.IsNullOrEmpty(client.Ipv6Address))
            clientIps.AddRange(client.Ipv6Address.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries));

        var grouped = await db.TrafficEntries
            .Where(t => t.Timestamp >= since && t.SourceIp != null && clientIps.Contains(t.SourceIp))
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
            .Where(t => t.Timestamp >= since && t.SourceIp != null && clientIps.Contains(t.SourceIp) && appNames.Contains(t.Application))
            .GroupBy(t => new { t.Application, t.DestinationDomain, t.DestinationIp, t.DestinationAsn, t.Port })
            .Select(g => new
            {
                g.Key.Application,
                Domain = g.Key.DestinationDomain,
                Ip = g.Key.DestinationIp,
                Asn = g.Key.DestinationAsn,
                Port = g.Key.Port,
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
                    .Select(d => new TrafficDestinationDto(d.Domain, d.Ip, d.Asn, d.Port, d.TxBytes, d.RxBytes, d.TxBytes + d.RxBytes))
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
                null,
                g.Sum(d => d.TxBytes),
                g.Sum(d => d.RxBytes),
                g.Sum(d => d.TxBytes + d.RxBytes)))
            .OrderByDescending(d => d.TotalBytes)
            .Take(15)
            .ToList();

        return Ok(new ClientTrafficSummaryDto(totalTx, totalRx, apps, topDestinations));
    }

    [HttpGet("clients/{clientId:long}/timeseries")]
    public async Task<ActionResult<IReadOnlyList<TrafficTimePointDto>>> GetClientTimeSeries(long clientId, [FromQuery] double hours = 1)
    {
        var client = await db.Clients.FindAsync(clientId);
        if (client == null) return NotFound();
        if (client.IpAddress == null) return Ok(Array.Empty<TrafficTimePointDto>());

        var since = DateTime.UtcNow.AddHours(-hours);

        // Collect all IPs for this client (IPv4 + all individual IPv6)
        var clientIps = new List<string> { client.IpAddress };
        if (!string.IsNullOrEmpty(client.Ipv6Address))
            clientIps.AddRange(client.Ipv6Address.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries));

        // Determine bucket size based on range
        var bucketSeconds = hours switch
        {
            <= 0.25 => 5,     // 15m → 5s buckets
            <= 1 => 10,       // 1h → 10s buckets
            <= 6 => 60,       // 6h → 1m buckets
            <= 24 => 300,     // 24h → 5m buckets
            _ => 900          // > 24h → 15m buckets
        };

        var raw = await db.TrafficEntries
            .Where(t => t.Timestamp >= since && t.SourceIp != null && clientIps.Contains(t.SourceIp))
            .Select(t => new { t.Timestamp, t.TxBytes, t.RxBytes })
            .ToListAsync();

        // Bucket into intervals
        var buckets = raw
            .GroupBy(t =>
            {
                var epoch = (long)(t.Timestamp - DateTime.UnixEpoch).TotalSeconds;
                var bucket = epoch - (epoch % bucketSeconds);
                return DateTime.UnixEpoch.AddSeconds(bucket);
            })
            .Select(g => new TrafficTimePointDto(
                g.Key,
                g.Sum(t => t.TxBytes) / bucketSeconds,
                g.Sum(t => t.RxBytes) / bucketSeconds
            ))
            .OrderBy(p => p.Timestamp)
            .ToList();

        return Ok(buckets);
    }

    [HttpGet("geo/{countryCode:length(2)}")]
    public async Task<ActionResult<GeoCountryDetailDto>> GetGeoCountryDetail(string countryCode, [FromQuery] double hours = 24)
    {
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
            p.Protocol, p.Port,
            p.Port is > 0 ? (ApplicationClassifier.ClassifyByPort(p.Protocol, p.Port.Value) ?? $"{p.Protocol}/{p.Port}") : p.Protocol,
            p.Tx, p.Rx, p.Tx + p.Rx
        )).ToList();

        // Top destinations (domain/IP)
        var topDests = await entries
            .GroupBy(t => new { t.DestinationDomain, t.DestinationIp, t.DestinationAsn })
            .Select(g => new { g.Key.DestinationDomain, g.Key.DestinationIp, g.Key.DestinationAsn, Tx = g.Sum(t => t.TxBytes), Rx = g.Sum(t => t.RxBytes) })
            .OrderByDescending(g => g.Tx + g.Rx)
            .Take(10)
            .ToListAsync();

        var destDtos = topDests.Select(d => new TrafficDestinationDto(
            d.DestinationDomain, d.DestinationIp, d.DestinationAsn, null, d.Tx, d.Rx, d.Tx + d.Rx
        )).ToList();

        return Ok(new GeoCountryDetailDto(
            countryCode, countryName, totalTx, totalRx, connCount,
            appDtos, protoDtos, destDtos
        ));
    }

    [HttpGet("geo")]
    public async Task<ActionResult<IReadOnlyList<GeoTrafficCountryDto>>> GetGeoTraffic([FromQuery] double hours = 24)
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

    [HttpGet("geo/active")]
    public ActionResult<IReadOnlyList<ActiveGeoCountryDto>> GetActiveGeoTraffic()
    {
        return Ok(pollingService.ActiveGeoCountries);
    }

    /// <summary>
    /// Filters traffic entries for a merged application name.
    /// "TCP" matches "TCP" and all "TCP/{port}" entries; same for "UDP".
    /// </summary>
    private static IQueryable<TrafficEntry> FilterByMergedApp(IQueryable<TrafficEntry> query, string appName)
    {
        if (appName is "TCP" or "UDP")
            return query.Where(t => t.Application == appName || t.Application.StartsWith(appName + "/"));
        return query.Where(t => t.Application == appName);
    }
}
