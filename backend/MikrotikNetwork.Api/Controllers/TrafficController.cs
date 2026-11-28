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
public class TrafficController(AppDbContext db, DevicePollingService pollingService, GeoIpService geoIp, ClientDirectory clientDirectory) : ControllerBase
{
    /// <summary>
    /// Explains how a connection is classified: the winning application plus every rule that matched,
    /// with its score and the evidence behind it. Supply whatever is known — when an IP is given the
    /// ASN is looked up locally and, unless a hostname is passed, a reverse DNS lookup is attempted.
    /// </summary>
    [HttpGet("classify")]
    public async Task<ActionResult<ClassificationExplainDto>> Classify(
        [FromQuery] string protocol = "TCP",
        [FromQuery] int? port = null,
        [FromQuery] int? srcPort = null,
        [FromQuery] string? ip = null,
        [FromQuery] string? hostname = null,
        [FromQuery] string? asName = null,
        [FromQuery] string? asDomain = null,
        [FromQuery] bool hostnameFromReverseDns = false)
    {
        if (ip != null && !System.Net.IPAddress.TryParse(ip, out _))
            return BadRequest(new ProblemDetails { Title = "Invalid IP address", Detail = ip });

        var fromReverseDns = hostnameFromReverseDns;

        if (ip != null && (asName == null || asDomain == null))
        {
            var geo = geoIp.Lookup(ip);
            asName ??= geo?.AsName;
            asDomain ??= geo?.AsDomain;
        }

        if (hostname == null && ip != null)
        {
            try
            {
                using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(2));
                var entry = await System.Net.Dns.GetHostEntryAsync(ip, cts.Token);
                hostname = entry.HostName;
                fromReverseDns = true;
            }
            catch
            {
                // no PTR record — classify without a hostname
            }
        }

        var result = ApplicationClassifier.Explain(protocol, port, asName, asDomain, hostname,
            maxCandidates: 15, hostnameFromReverseDns: fromReverseDns, sourcePort: srcPort);

        return Ok(new ClassificationExplainDto(
            result.App, result.Source, protocol.ToUpperInvariant(), port, srcPort, ip, hostname, asName, asDomain,
            result.Candidates.Select(c => new ClassificationCandidateDto(c.App, c.Score, c.Source, c.Evidence)).ToList()));
    }

    /// <summary>
    /// Applies the externalOnly filter: excludes traffic with no DestinationCountry (i.e. internal/private IPs).
    /// </summary>
    private static IQueryable<TrafficEntry> ApplyExternalFilter(IQueryable<TrafficEntry> query, bool externalOnly)
        => externalOnly ? query.Where(t => t.DestinationCountry != null) : query;

    [HttpGet("applications")]
    public async Task<ActionResult<TrafficSummaryDto>> GetByApplication([FromQuery] double hours = 24, [FromQuery] Guid? deviceId = null, [FromQuery] bool externalOnly = false)
    {
        var since = DateTime.UtcNow.AddHours(-hours);

        // Both the per-application totals and the top-5-destinations-per-application breakdown
        // read from the same filtered row set, so they're combined into ONE query (one full
        // table scan, one round trip) via UNION ALL with a "RowType" discriminator, instead of
        // two separate queries each re-scanning the whole time range. Destinations are ranked by
        // first aggregating to (Application, destination, Protocol) — the one unavoidable full
        // scan — then ranking the much-smaller aggregated set (thousands of rows, not hundreds of
        // thousands): ranking directly against the raw filtered rows instead forces Postgres to
        // materialize + sort the whole row set twice for the merge join (measured ~3s against
        // production, worse than the original per-application N+1 loop this replaced).
        //
        // Postgres's JIT compiler kicks in once the plan cost crosses jit_above_cost (default
        // 100000), which this query does. Measured on production: ~1073ms with JIT on vs.
        // ~358-566ms with JIT off — the JIT compilation overhead exceeds any execution-time
        // savings for this query shape. SET LOCAL only takes effect for the remainder of the
        // current transaction, so it must be wrapped in an explicit transaction (Npgsql-only;
        // unit tests run against SQLite, which has no notion of JIT).
        var isNpgsql = db.Database.IsNpgsql();
        await using var tx = isNpgsql ? await db.Database.BeginTransactionAsync() : null;
        if (isNpgsql)
            await db.Database.ExecuteSqlRawAsync("SET LOCAL jit = off");

        var rows = await db.Database.SqlQuery<CombinedRow>($"""
            WITH agg AS (
                SELECT "Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "Port", "Protocol",
                       SUM("TxBytes") AS "TxBytes", SUM("RxBytes") AS "RxBytes"
                FROM "TrafficEntries"
                WHERE "Timestamp" >= {since}
                  AND "IsRouterOriginated" = false
                  -- Explicit casts avoid Npgsql error 42P18 "could not determine data type of
                  -- parameter": the IS NULL check alone gives Postgres no type context for a
                  -- null Guid? parameter, since it's a separate placeholder from the "= " usage.
                  -- Cast to TEXT (not uuid) so SQLite's type-affinity rules don't mangle it too
                  -- (SQLite has no "uuid" affinity keyword and would fall back to NUMERIC).
                  AND (CAST({deviceId} AS TEXT) IS NULL OR CAST("DeviceId" AS TEXT) = CAST({deviceId} AS TEXT))
                  AND ({externalOnly} = false OR "DestinationCountry" IS NOT NULL)
                GROUP BY "Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "Port", "Protocol"
            ),
            app_totals AS (
                SELECT "Application", SUM("TxBytes") AS "TxBytes", SUM("RxBytes") AS "RxBytes"
                FROM agg
                GROUP BY "Application"
            ),
            dest_totals AS (
                SELECT "Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "Port",
                       SUM("TxBytes") AS "TxBytes", SUM("RxBytes") AS "RxBytes"
                FROM agg
                GROUP BY "Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "Port"
            ),
            ranked AS (
                SELECT "Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "Port",
                       ROW_NUMBER() OVER (
                           PARTITION BY "Application"
                           ORDER BY "TxBytes" + "RxBytes" DESC
                       ) AS "Rank"
                FROM dest_totals
            )
            SELECT 'app' AS "RowType", "Application", CAST(NULL AS text) AS "Domain", CAST(NULL AS text) AS "Ip",
                   CAST(NULL AS text) AS "Asn", CAST(NULL AS int) AS "Port", CAST(NULL AS text) AS "Protocol",
                   "TxBytes", "RxBytes"
            FROM app_totals
            UNION ALL
            SELECT 'dest', a."Application", a."DestinationDomain", a."DestinationIp", a."DestinationAsn", a."Port", a."Protocol",
                   a."TxBytes", a."RxBytes"
            FROM agg a
            JOIN ranked r
              ON a."Application" = r."Application"
             AND (a."DestinationDomain" = r."DestinationDomain" OR (a."DestinationDomain" IS NULL AND r."DestinationDomain" IS NULL))
             AND (a."DestinationIp" = r."DestinationIp" OR (a."DestinationIp" IS NULL AND r."DestinationIp" IS NULL))
             AND (a."DestinationAsn" = r."DestinationAsn" OR (a."DestinationAsn" IS NULL AND r."DestinationAsn" IS NULL))
             AND (a."Port" = r."Port" OR (a."Port" IS NULL AND r."Port" IS NULL))
            WHERE r."Rank" <= 5
            """).ToListAsync();

        if (tx is not null)
            await tx.CommitAsync();

        var grouped = rows
            .Where(r => r.RowType == "app")
            .Select(r => new { r.Application, r.TxBytes, r.RxBytes })
            .OrderByDescending(g => g.TxBytes + g.RxBytes)
            .ToList();

        var totalTx = grouped.Sum(g => g.TxBytes);
        var totalRx = grouped.Sum(g => g.RxBytes);
        var grandTotal = totalTx + totalRx;

        var destByApp = rows
            .Where(r => r.RowType == "dest")
            .GroupBy(d => d.Application)
            .ToDictionary(
                g => g.Key,
                g => (IReadOnlyList<TrafficDestinationDto>)g
                    .GroupBy(d => new { d.Domain, d.Ip, d.Asn, d.Port })
                    .Select(dg => new TrafficDestinationDto(
                        dg.Key.Domain, dg.Key.Ip, dg.Key.Asn, dg.Key.Port,
                        MergeProtocolStrings(dg.Select(x => x.Protocol)),
                        dg.Sum(x => x.TxBytes), dg.Sum(x => x.RxBytes),
                        dg.Sum(x => x.TxBytes + x.RxBytes)))
                    .OrderByDescending(d => d.TotalBytes)
                    .Take(5)
                    .ToList());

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

    private record CombinedRow(string RowType, string Application, string? Domain, string? Ip, string? Asn, int? Port, string? Protocol, long TxBytes, long RxBytes);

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
                .Select(g => new TrafficDestinationDto(g.Key.Domain, g.Key.Ip, g.Key.Asn, g.First().Port,
                    MergeProtocolStrings(g.Select(x => x.Protocol)),
                    g.Sum(x => x.TxBytes), g.Sum(x => x.RxBytes), g.Sum(x => x.TotalBytes)))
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
                .Select(g => new TrafficDestinationDto(g.Key.Domain, g.Key.Ip, g.Key.Asn, g.First().Port,
                    MergeProtocolStrings(g.Select(x => x.Protocol)),
                    g.Sum(x => x.TxBytes), g.Sum(x => x.RxBytes), g.Sum(x => x.TotalBytes)))
                .OrderByDescending(d => d.TotalBytes)
                .Take(5)
                .ToList();
            result.Add(new TrafficByApplicationDto("UDP", tx, rx, tx + rx, 0, allDests, portBreakdown));
        }

        return result;
    }

    [HttpGet("search")]
    public async Task<ActionResult<TrafficSearchResultDto>> SearchTraffic([FromQuery] string q, [FromQuery] double hours = 24, [FromQuery] bool externalOnly = false)
    {
        if (string.IsNullOrWhiteSpace(q) || q.Length < 2)
            return Ok(new TrafficSearchResultDto([]));

        var since = DateTime.UtcNow.AddHours(-hours);
        var term = q.Trim().ToLower();

        // Search across applications, domains, IPs, ASNs
        var matchingEntries = ApplyExternalFilter(db.TrafficEntries
            .Where(t => t.Timestamp >= since && !t.IsRouterOriginated && (
                (t.Application != null && t.Application.ToLower().Contains(term)) ||
                (t.DestinationDomain != null && t.DestinationDomain.ToLower().Contains(term)) ||
                (t.DestinationIp != null && t.DestinationIp.ToLower().Contains(term)) ||
                (t.DestinationAsn != null && t.DestinationAsn.ToLower().Contains(term)) ||
                (t.SourceIp != null && t.SourceIp.ToLower().Contains(term))
            )), externalOnly);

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
        var clients = await clientDirectory.GetAsync(HttpContext?.RequestAborted ?? CancellationToken.None);
        string? NameOf(string ip) => clients.FindIp(ip) is { HasName: true } c ? c.Name : null;

        var clientsByApp = clientData
            .GroupBy(c => c.Application)
            .ToDictionary(
                g => g.Key,
                g => g.OrderByDescending(c => c.TxBytes + c.RxBytes)
                    .Take(10)
                    .Select(c => new TrafficByClientDto(c.SourceIp, NameOf(c.SourceIp), c.TxBytes, c.RxBytes))
                    .ToList() as IReadOnlyList<TrafficByClientDto>
            );

        // Top destinations per matched application
        var destData = await matchingEntries
            .GroupBy(t => new { t.Application, t.DestinationDomain, t.DestinationIp, t.DestinationAsn, t.Port, t.Protocol, t.DestinationCountry })
            .Select(g => new
            {
                Application = g.Key.Application,
                Domain = g.Key.DestinationDomain,
                Ip = g.Key.DestinationIp,
                Asn = g.Key.DestinationAsn,
                Port = g.Key.Port,
                Protocol = g.Key.Protocol,
                Country = g.Key.DestinationCountry,
                TxBytes = g.Sum(t => t.TxBytes),
                RxBytes = g.Sum(t => t.RxBytes)
            })
            .ToListAsync();

        var destsByApp = destData
            .GroupBy(d => d.Application)
            .ToDictionary(
                g => g.Key,
                g => g.GroupBy(d => new { d.Domain, d.Ip, d.Asn, d.Port })
                    .Select(dg => new TrafficDestinationDto(
                        dg.Key.Domain, dg.Key.Ip, dg.Key.Asn, dg.Key.Port,
                        MergeProtocolStrings(dg.Select(x => x.Protocol)),
                        dg.Sum(x => x.TxBytes), dg.Sum(x => x.RxBytes),
                        dg.Sum(x => x.TxBytes + x.RxBytes),
                        dg.Where(x => x.Country != null)
                          .GroupBy(x => x.Country!)
                          .OrderByDescending(cg => cg.Sum(x => x.TxBytes + x.RxBytes))
                          .Select(cg => cg.Key)
                          .FirstOrDefault()))
                    .OrderByDescending(d => d.TotalBytes)
                    .Take(5)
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
    public async Task<ActionResult<IReadOnlyList<TrafficDestinationDto>>> GetDestinationsByApplication(string appName, [FromQuery] double hours = 24, [FromQuery] bool externalOnly = false)
    {
        var since = DateTime.UtcNow.AddHours(-hours);

        var baseQuery = db.TrafficEntries.Where(t => t.Timestamp >= since && !t.IsRouterOriginated);
        baseQuery = FilterByMergedApp(baseQuery, appName);
        baseQuery = ApplyExternalFilter(baseQuery, externalOnly);

        var grouped = await baseQuery
            .GroupBy(t => new { t.DestinationDomain, t.DestinationIp, t.DestinationAsn, t.Port, t.Protocol, t.DestinationCountry })
            .Select(g => new
            {
                Domain = g.Key.DestinationDomain,
                Ip = g.Key.DestinationIp,
                Asn = g.Key.DestinationAsn,
                Port = g.Key.Port,
                Protocol = g.Key.Protocol,
                Country = g.Key.DestinationCountry,
                TxBytes = g.Sum(t => t.TxBytes),
                RxBytes = g.Sum(t => t.RxBytes)
            })
            .ToListAsync();

        var result = grouped
            .GroupBy(g => new { g.Domain, g.Ip, g.Asn, g.Port })
            .Select(dg => new TrafficDestinationDto(
                dg.Key.Domain, dg.Key.Ip, dg.Key.Asn, dg.Key.Port,
                MergeProtocolStrings(dg.Select(x => x.Protocol)),
                dg.Sum(x => x.TxBytes), dg.Sum(x => x.RxBytes),
                dg.Sum(x => x.TxBytes + x.RxBytes),
                dg.Where(x => x.Country != null)
                  .GroupBy(x => x.Country!)
                  .OrderByDescending(cg => cg.Sum(x => x.TxBytes + x.RxBytes))
                  .Select(cg => cg.Key)
                  .FirstOrDefault()))
            .OrderByDescending(d => d.TotalBytes)
            .Take(50)
            .ToList();

        return Ok(result);
    }

    [HttpGet("applications/clients/{*appName}")]
    public async Task<ActionResult<IReadOnlyList<TrafficByClientDto>>> GetClientsByApplication(string appName, [FromQuery] double hours = 24, [FromQuery] bool externalOnly = false)
    {
        var since = DateTime.UtcNow.AddHours(-hours);

        var baseQuery = db.TrafficEntries.Where(t => t.Timestamp >= since && !t.IsRouterOriginated && (t.SourceMac != null || t.SourceIp != null));
        baseQuery = FilterByMergedApp(baseQuery, appName);
        baseQuery = ApplyExternalFilter(baseQuery, externalOnly);

        // Group by MAC when available for accurate client attribution across IP changes;
        // fall back to SourceIp for legacy entries without SourceMac
        var grouped = await baseQuery
            .GroupBy(t => t.SourceMac ?? t.SourceIp!)
            .Select(g => new
            {
                Key = g.Key,
                SourceIp = g.OrderByDescending(t => t.Timestamp).Select(t => t.SourceIp).FirstOrDefault(),
                TxBytes = g.Sum(t => t.TxBytes),
                RxBytes = g.Sum(t => t.RxBytes)
            })
            .OrderByDescending(g => g.TxBytes + g.RxBytes)
            .ToListAsync();

        // Resolve hostnames by MAC (primary) or IP (fallback)
        var clients = await clientDirectory.GetAsync(HttpContext?.RequestAborted ?? CancellationToken.None);

        var result = grouped.Select(g => new TrafficByClientDto(
            g.SourceIp ?? g.Key,
            clients.Resolve(g.Key, g.SourceIp) is { HasName: true } c ? c.Name : null,
            g.TxBytes,
            g.RxBytes
        )).ToList();

        return Ok(result);
    }

    [HttpGet("clients/{clientId:long}/applications")]
    public async Task<ActionResult<ClientTrafficSummaryDto>> GetApplicationsByClient(
        long clientId,
        [FromQuery] double hours = 24,
        [FromQuery] bool externalOnly = false,
        [FromQuery] DateTime? from = null,
        [FromQuery] DateTime? to = null)
    {
        if (from.HasValue && to.HasValue && from.Value >= to.Value)
            return Problem(statusCode: StatusCodes.Status400BadRequest, title: "'from' must be before 'to'");

        var client = await db.Clients.FindAsync(clientId);
        if (client == null) return NotFound();
        if (client.IpAddress == null && client.MacAddress == null) return Ok(new ClientTrafficSummaryDto(0, 0, [], []));

        // An explicit from/to window (the client timeline's selection) overrides the rolling "last N hours"
        var since = from?.ToUniversalTime() ?? DateTime.UtcNow.AddHours(-hours);
        DateTime? until = to?.ToUniversalTime();
        var mac = client.MacAddress.ToUpperInvariant();

        // Collect all IPs for this client (IPv4 + all individual IPv6 addresses) — used as fallback for legacy entries without SourceMac
        var clientIps = new List<string>();
        if (client.IpAddress != null) clientIps.Add(client.IpAddress);
        if (!string.IsNullOrEmpty(client.Ipv6Address))
            clientIps.AddRange(client.Ipv6Address.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries));

        // Match by MAC (handles IP changes), with IP fallback for entries before SourceMac was added
        var clientQuery = ApplyExternalFilter(
            db.TrafficEntries.Where(t => t.Timestamp >= since && (until == null || t.Timestamp < until) && (
                t.SourceMac == mac ||
                (t.SourceMac == null && t.SourceIp != null && clientIps.Contains(t.SourceIp))
            )),
            externalOnly);

        var grouped = await clientQuery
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
        var destQuery = await ApplyExternalFilter(
            db.TrafficEntries.Where(t => t.Timestamp >= since && (until == null || t.Timestamp < until) && appNames.Contains(t.Application) && (
                t.SourceMac == mac ||
                (t.SourceMac == null && t.SourceIp != null && clientIps.Contains(t.SourceIp))
            )),
            externalOnly)
            .GroupBy(t => new { t.Application, t.DestinationDomain, t.DestinationIp, t.DestinationAsn, t.Port, t.Protocol })
            .Select(g => new
            {
                g.Key.Application,
                Domain = g.Key.DestinationDomain,
                Ip = g.Key.DestinationIp,
                Asn = g.Key.DestinationAsn,
                Port = g.Key.Port,
                Protocol = g.Key.Protocol,
                TxBytes = g.Sum(t => t.TxBytes),
                RxBytes = g.Sum(t => t.RxBytes)
            })
            .ToListAsync();

        var destByApp = destQuery
            .GroupBy(d => d.Application)
            .ToDictionary(
                g => g.Key,
                g => g.GroupBy(d => new { d.Domain, d.Ip, d.Asn, d.Port })
                    .Select(dg => new TrafficDestinationDto(
                        dg.Key.Domain, dg.Key.Ip, dg.Key.Asn, dg.Key.Port,
                        MergeProtocolStrings(dg.Select(x => x.Protocol)),
                        dg.Sum(x => x.TxBytes), dg.Sum(x => x.RxBytes),
                        dg.Sum(x => x.TxBytes + x.RxBytes)))
                    .OrderByDescending(d => d.TotalBytes)
                    .Take(5)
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
                MergeProtocolStrings(g.Select(x => x.Protocol)),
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
        if (client.IpAddress == null && client.MacAddress == null) return Ok(Array.Empty<TrafficTimePointDto>());

        var since = DateTime.UtcNow.AddHours(-hours);
        var mac = client.MacAddress.ToUpperInvariant();

        // Collect all IPs for this client (IPv4 + all individual IPv6) — fallback for legacy entries
        var clientIps = new List<string>();
        if (client.IpAddress != null) clientIps.Add(client.IpAddress);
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

        // Match by MAC (handles IP changes), with IP fallback for entries before SourceMac was added
        var raw = await db.TrafficEntries
            .Where(t => t.Timestamp >= since && (
                t.SourceMac == mac ||
                (t.SourceMac == null && t.SourceIp != null && clientIps.Contains(t.SourceIp))
            ))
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

    /// <summary>
    /// A client's activity over the last <paramref name="hours"/>, split into <paramref name="slots"/>
    /// equal slots with the bytes of every application in each — feeds the client timeline bar.
    /// </summary>
    [HttpGet("clients/{clientId:long}/activity")]
    public async Task<ActionResult<ClientActivityDto>> GetClientActivity(
        long clientId,
        [FromQuery] double hours = 24,
        [FromQuery] int slots = 60,
        [FromQuery] bool externalOnly = false)
    {
        if (hours <= 0 || hours > 24 * 31)
            return Problem(statusCode: StatusCodes.Status400BadRequest, title: "'hours' must be between 0 and 744");
        if (slots < 1 || slots > 500)
            return Problem(statusCode: StatusCodes.Status400BadRequest, title: "'slots' must be between 1 and 500");

        var client = await db.Clients.FindAsync(clientId);
        if (client == null) return NotFound();

        // Slots sit on multiples of slotMs since the epoch, so they don't shift between polls and
        // the frontend can compute the same boundaries; the newest slot is the one still filling.
        var slotMs = (long)Math.Round(hours * 3_600_000 / slots);
        var nowMs = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds();
        var firstSlotMs = nowMs / slotMs * slotMs - (slots - 1) * slotMs;
        var since = DateTime.UnixEpoch.AddMilliseconds(firstSlotMs);
        var mac = client.MacAddress.ToUpperInvariant();

        var clientIps = new List<string>();
        if (client.IpAddress != null) clientIps.Add(client.IpAddress);
        if (!string.IsNullOrEmpty(client.Ipv6Address))
            clientIps.AddRange(client.Ipv6Address.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries));

        // Collapse to one row per poll and application in the database (a poll writes one row per
        // connection), then bucket into slots here
        var perPoll = await ApplyExternalFilter(
            db.TrafficEntries.Where(t => t.Timestamp >= since && (
                t.SourceMac == mac ||
                (t.SourceMac == null && t.SourceIp != null && clientIps.Contains(t.SourceIp))
            )),
            externalOnly)
            .GroupBy(t => new { t.Timestamp, t.Application })
            .Select(g => new { g.Key.Timestamp, g.Key.Application, TxBytes = g.Sum(t => t.TxBytes), RxBytes = g.Sum(t => t.RxBytes) })
            .ToListAsync();

        var result = perPoll
            .GroupBy(r =>
            {
                var ms = (long)(DateTime.SpecifyKind(r.Timestamp, DateTimeKind.Utc) - DateTime.UnixEpoch).TotalMilliseconds;
                return ms - (ms - firstSlotMs) % slotMs;
            })
            .OrderBy(g => g.Key)
            .Select(g => new ClientActivitySlotDto(
                DateTime.UnixEpoch.AddMilliseconds(g.Key),
                g.GroupBy(r => r.Application)
                    .Select(a => new TrafficTimelineSeriesDto(a.Key, a.Sum(r => r.TxBytes), a.Sum(r => r.RxBytes)))
                    .Where(a => a.TxBytes + a.RxBytes > 0)
                    .OrderByDescending(a => a.TxBytes + a.RxBytes)
                    .ToList()))
            .Where(s => s.Applications.Count > 0)
            .ToList();

        return Ok(new ClientActivityDto(slotMs, result));
    }

    [HttpGet("geo/{countryCode:length(2)}")]
    public async Task<ActionResult<GeoCountryDetailDto>> GetGeoCountryDetail(string countryCode, [FromQuery] double hours = 24)
    {
        countryCode = countryCode.ToUpperInvariant();
        var since = DateTime.UtcNow.AddHours(-hours);

        // Country name from GeoTrafficSummaries
        var countryName = await db.GeoTrafficSummaries
            .Where(g => g.CountryCode == countryCode && g.CountryName != null)
            .Select(g => g.CountryName)
            .FirstOrDefaultAsync();

        // The summary totals, top apps, top protocols and top destinations all read from the
        // same filtered row set, so they're combined into ONE query via a materialized CTE
        // instead of 6 separate scans (measured: 3.6s on prod at hours=168/~660K rows for a busy
        // country, down to ~1.2s combined). work_mem is raised for the duration of this
        // transaction because the filtered set is too big for the default 4MB, which otherwise
        // forces the CTE to spill to disk (measured ~2x slower than an in-memory materialization).
        var isNpgsql = db.Database.IsNpgsql();
        await using var tx = isNpgsql ? await db.Database.BeginTransactionAsync() : null;
        if (isNpgsql)
        {
            await db.Database.ExecuteSqlRawAsync("SET LOCAL jit = off");
            await db.Database.ExecuteSqlRawAsync("SET LOCAL work_mem = '128MB'");
        }

        var rows = await db.Database.SqlQuery<GeoCombinedRow>($"""
            WITH filtered AS MATERIALIZED (
                SELECT "Application", "Protocol", "Port", "DestinationDomain", "DestinationIp", "DestinationAsn",
                       "TxBytes", "RxBytes"
                FROM "TrafficEntries"
                WHERE "Timestamp" >= {since}
                  AND "IsRouterOriginated" = false
                  AND "DestinationCountry" = {countryCode}
            ),
            summary AS (
                SELECT SUM("TxBytes") AS "TxBytes", SUM("RxBytes") AS "RxBytes", COUNT(*) AS "Cnt"
                FROM filtered
            ),
            app_totals AS (
                SELECT "Application", SUM("TxBytes") AS "TxBytes", SUM("RxBytes") AS "RxBytes"
                FROM filtered
                GROUP BY "Application"
                ORDER BY SUM("TxBytes" + "RxBytes") DESC
                LIMIT 10
            ),
            proto_totals AS (
                SELECT "Protocol", "Port", SUM("TxBytes") AS "TxBytes", SUM("RxBytes") AS "RxBytes"
                FROM filtered
                GROUP BY "Protocol", "Port"
                ORDER BY SUM("TxBytes" + "RxBytes") DESC
                LIMIT 10
            ),
            dest_pairs AS (
                SELECT "DestinationDomain", "DestinationIp", "DestinationAsn", "Protocol",
                       SUM("TxBytes") AS "TxBytes", SUM("RxBytes") AS "RxBytes"
                FROM filtered
                GROUP BY "DestinationDomain", "DestinationIp", "DestinationAsn", "Protocol"
            ),
            dest_totals AS (
                SELECT "DestinationDomain", "DestinationIp", "DestinationAsn",
                       string_agg(DISTINCT lower("Protocol"), '/' ORDER BY lower("Protocol")) AS "Protocol",
                       SUM("TxBytes") AS "TxBytes", SUM("RxBytes") AS "RxBytes"
                FROM dest_pairs
                GROUP BY "DestinationDomain", "DestinationIp", "DestinationAsn"
                ORDER BY SUM("TxBytes" + "RxBytes") DESC
                LIMIT 10
            )
            SELECT 'summary' AS "RowType", CAST(NULL AS text) AS "Application", CAST(NULL AS text) AS "Domain",
                   CAST(NULL AS text) AS "Ip", CAST(NULL AS text) AS "Asn", CAST(NULL AS int) AS "Port",
                   CAST(NULL AS text) AS "Protocol", "TxBytes", "RxBytes", "Cnt"
            FROM summary
            UNION ALL
            SELECT 'app', "Application", NULL, NULL, NULL, NULL, NULL, "TxBytes", "RxBytes", CAST(NULL AS bigint)
            FROM app_totals
            UNION ALL
            SELECT 'proto', NULL, NULL, NULL, NULL, "Port", "Protocol", "TxBytes", "RxBytes", CAST(NULL AS bigint)
            FROM proto_totals
            UNION ALL
            SELECT 'dest', NULL, "DestinationDomain", "DestinationIp", "DestinationAsn", NULL, "Protocol", "TxBytes", "RxBytes", CAST(NULL AS bigint)
            FROM dest_totals
            """).ToListAsync();

        if (tx is not null)
            await tx.CommitAsync();

        var summary = rows.First(r => r.RowType == "summary");
        var totalTx = summary.TxBytes;
        var totalRx = summary.RxBytes;
        var connCount = summary.Cnt ?? 0;
        var grandTotal = totalTx + totalRx;

        var appDtos = rows
            .Where(r => r.RowType == "app")
            .OrderByDescending(r => r.TxBytes + r.RxBytes)
            .Select(a => new GeoCountryApplicationDto(
                a.Application!, a.TxBytes, a.RxBytes, a.TxBytes + a.RxBytes,
                grandTotal > 0 ? Math.Round((double)(a.TxBytes + a.RxBytes) / grandTotal * 100, 1) : 0
            )).ToList();

        var protoDtos = rows
            .Where(r => r.RowType == "proto")
            .OrderByDescending(r => r.TxBytes + r.RxBytes)
            .Select(p => new GeoCountryProtocolDto(
                p.Protocol!, p.Port,
                p.Port is > 0 ? (ApplicationClassifier.ClassifyByPort(p.Protocol!, p.Port.Value) ?? $"{p.Protocol}/{p.Port}") : p.Protocol!,
                p.TxBytes, p.RxBytes, p.TxBytes + p.RxBytes
            )).ToList();

        var destDtos = rows
            .Where(r => r.RowType == "dest")
            .OrderByDescending(r => r.TxBytes + r.RxBytes)
            .Select(d => new TrafficDestinationDto(
                d.Domain, d.Ip, d.Asn, null, d.Protocol!, d.TxBytes, d.RxBytes, d.TxBytes + d.RxBytes
            )).ToList();

        return Ok(new GeoCountryDetailDto(
            countryCode, countryName, totalTx, totalRx, connCount,
            appDtos, protoDtos, destDtos
        ));
    }

    private record GeoCombinedRow(string RowType, string? Application, string? Domain, string? Ip, string? Asn, int? Port, string? Protocol, long TxBytes, long RxBytes, long? Cnt);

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

    [HttpGet("timeseries")]
    public async Task<ActionResult<TrafficTimelineDto>> GetTrafficTimeline(
        [FromQuery] double hours = 24,
        [FromQuery] int topN = 10,
        [FromQuery] Guid? deviceId = null,
        [FromQuery] bool externalOnly = false)
    {
        var since = DateTime.UtcNow.AddHours(-hours);

        // Determine bucket size based on range
        var bucketSeconds = hours switch
        {
            <= 0.25 => 10,     // 15m → 10s buckets
            <= 1 => 30,        // 1h → 30s buckets
            <= 6 => 120,       // 6h → 2m buckets
            <= 24 => 300,      // 24h → 5m buckets
            <= 168 => 1800,    // 7d → 30m buckets
            _ => 3600          // > 7d → 1h buckets
        };

        var hasDeviceFilter = deviceId.HasValue;
        var deviceIds = deviceId.HasValue ? new[] { deviceId.Value } : Array.Empty<Guid>();

        // Bucket sizes of 60s+ are always a whole multiple of the TrafficEntries1Min continuous
        // aggregate's granularity, so those windows (6h/24h/7d/>7d — the ones with hundreds of
        // thousands of raw rows to scan) read from the pre-aggregated rollup instead. Shorter
        // windows (<=1h, 10s/30s buckets) are finer than the aggregate and already touch few
        // enough raw rows to be cheap, so they keep scanning TrafficEntries directly. The
        // aggregate is Postgres/TimescaleDB-only, so SQLite (unit tests) always uses the raw path.
        var rows = bucketSeconds % 60 == 0 && db.Database.IsNpgsql()
            ? await GetTimelineFromAggregateAsync(since, bucketSeconds, topN, hasDeviceFilter, deviceIds, externalOnly)
            : await GetTimelineFromRawAsync(since, bucketSeconds, topN, hasDeviceFilter, deviceIds, externalOnly);

        // Build top-app list (ordered by rank, as computed in SQL)
        var topApps = rows
            .Where(r => r.RowType == "app")
            .OrderBy(r => r.Rank)
            .Select(r => r.Application)
            .ToList();

        var bucketRows = rows.Where(r => r.RowType == "bucket").ToList();

        // Build series names (top apps + Other if exists)
        var seriesNames = topApps.ToList();
        if (bucketRows.Any(b => b.Application == "Other"))
            seriesNames.Add("Other");

        // Build timeline points
        var points = bucketRows
            .GroupBy(b => b.Bucket!.Value)
            .OrderBy(g => g.Key)
            .Select(g => new TrafficTimelinePointDto(
                g.Key,
                g.Select(x => new TrafficTimelineSeriesDto(x.Application, x.TxBytes, x.RxBytes)).ToList()
            ))
            .ToList();

        // Find peak
        long peakBps = 0;
        DateTime? peakTime = null;
        foreach (var pt in points)
        {
            var totalBps = pt.Series.Sum(s => s.TxBytes + s.RxBytes);
            if (totalBps > peakBps)
            {
                peakBps = totalBps;
                peakTime = pt.Timestamp;
            }
        }

        return Ok(new TrafficTimelineDto(points, seriesNames, peakBps, peakTime));
    }

    // Same shape as GetTimelineFromAggregateAsync below, scanning raw TrafficEntries directly —
    // used for windows finer than the continuous aggregate's 1-minute granularity (<=1h) and as
    // the SQLite (unit test) fallback. "bucket_agg" is referenced twice (ranking + per-bucket
    // series) so it's marked MATERIALIZED to guarantee Postgres computes it once and reuses the
    // result instead of re-scanning.
    private async Task<List<TimeseriesCombinedRow>> GetTimelineFromRawAsync(
        DateTime since, int bucketSeconds, int topN, bool hasDeviceFilter, Guid[] deviceIds, bool externalOnly)
        => await db.Database.SqlQuery<TimeseriesCombinedRow>($"""
            WITH bucket_agg AS MATERIALIZED (
                SELECT
                    EXTRACT(EPOCH FROM "Timestamp")::bigint / {bucketSeconds} AS bucket_num,
                    "Application",
                    SUM("TxBytes") AS tx,
                    SUM("RxBytes") AS rx
                FROM "TrafficEntries"
                WHERE "Timestamp" >= {since}
                  AND "IsRouterOriginated" = false
                  AND (NOT {hasDeviceFilter}::boolean OR "DeviceId" = ANY({deviceIds}))
                  AND (NOT {externalOnly}::boolean OR "DestinationCountry" IS NOT NULL)
                GROUP BY bucket_num, "Application"
            ),
            app_totals AS (
                SELECT "Application",
                       SUM(tx + rx) AS "Total",
                       ROW_NUMBER() OVER (ORDER BY SUM(tx + rx) DESC) AS "Rank"
                FROM bucket_agg
                GROUP BY "Application"
                ORDER BY SUM(tx + rx) DESC
                LIMIT {topN}
            )
            SELECT 'app' AS "RowType", CAST(NULL AS timestamptz) AS "Bucket", at."Application",
                   at."Total" AS "TxBytes", 0::bigint AS "RxBytes", at."Rank"::int AS "Rank"
            FROM app_totals at
            UNION ALL
            SELECT 'bucket' AS "RowType",
                   to_timestamp(ba.bucket_num * {bucketSeconds}::bigint) AT TIME ZONE 'UTC' AS "Bucket",
                   CASE WHEN ba."Application" IN (SELECT "Application" FROM app_totals) THEN ba."Application" ELSE 'Other' END AS "Application",
                   SUM(ba.tx)::bigint / {bucketSeconds} AS "TxBytes",
                   SUM(ba.rx)::bigint / {bucketSeconds} AS "RxBytes",
                   0 AS "Rank"
            FROM bucket_agg ba
            GROUP BY ba.bucket_num, CASE WHEN ba."Application" IN (SELECT "Application" FROM app_totals) THEN ba."Application" ELSE 'Other' END
            """).ToListAsync();

    // Reads from the TrafficEntries1Min continuous aggregate (see migration
    // AddTrafficEntries1MinContinuousAggregate) instead of raw TrafficEntries — thousands of
    // pre-summed rows instead of hundreds of thousands, since bucketSeconds here is always a
    // whole multiple of the aggregate's 1-minute granularity.
    private async Task<List<TimeseriesCombinedRow>> GetTimelineFromAggregateAsync(
        DateTime since, int bucketSeconds, int topN, bool hasDeviceFilter, Guid[] deviceIds, bool externalOnly)
        => await db.Database.SqlQuery<TimeseriesCombinedRow>($"""
            WITH bucket_agg AS MATERIALIZED (
                SELECT
                    EXTRACT(EPOCH FROM "Bucket")::bigint / {bucketSeconds} AS bucket_num,
                    "Application",
                    SUM("TxBytes") AS tx,
                    SUM("RxBytes") AS rx
                FROM "TrafficEntries1Min"
                WHERE "Bucket" >= {since}
                  AND (NOT {hasDeviceFilter}::boolean OR "DeviceId" = ANY({deviceIds}))
                  AND (NOT {externalOnly}::boolean OR "IsExternal" = true)
                GROUP BY bucket_num, "Application"
            ),
            app_totals AS (
                SELECT "Application",
                       SUM(tx + rx) AS "Total",
                       ROW_NUMBER() OVER (ORDER BY SUM(tx + rx) DESC) AS "Rank"
                FROM bucket_agg
                GROUP BY "Application"
                ORDER BY SUM(tx + rx) DESC
                LIMIT {topN}
            )
            SELECT 'app' AS "RowType", CAST(NULL AS timestamptz) AS "Bucket", at."Application",
                   at."Total" AS "TxBytes", 0::bigint AS "RxBytes", at."Rank"::int AS "Rank"
            FROM app_totals at
            UNION ALL
            SELECT 'bucket' AS "RowType",
                   to_timestamp(ba.bucket_num * {bucketSeconds}::bigint) AT TIME ZONE 'UTC' AS "Bucket",
                   CASE WHEN ba."Application" IN (SELECT "Application" FROM app_totals) THEN ba."Application" ELSE 'Other' END AS "Application",
                   SUM(ba.tx)::bigint / {bucketSeconds} AS "TxBytes",
                   SUM(ba.rx)::bigint / {bucketSeconds} AS "RxBytes",
                   0 AS "Rank"
            FROM bucket_agg ba
            GROUP BY ba.bucket_num, CASE WHEN ba."Application" IN (SELECT "Application" FROM app_totals) THEN ba."Application" ELSE 'Other' END
            """).ToListAsync();

    private record TimeseriesCombinedRow(string RowType, DateTime? Bucket, string Application, long TxBytes, long RxBytes, int Rank);

    [HttpGet("timeseries/talkers")]
    public async Task<ActionResult<TopTalkerTimelineDto>> GetTopTalkersTimeline(
        [FromQuery] double hours = 24,
        [FromQuery] int topN = 10,
        [FromQuery] Guid? deviceId = null,
        [FromQuery] bool externalOnly = false)
    {
        var since = DateTime.UtcNow.AddHours(-hours);

        var query = db.TrafficEntries.Where(t => t.Timestamp >= since && !t.IsRouterOriginated && (t.SourceMac != null || t.SourceIp != null));
        if (deviceId.HasValue)
            query = query.Where(t => t.DeviceId == deviceId.Value);
        query = ApplyExternalFilter(query, externalOnly);

        var bucketSeconds = hours switch
        {
            <= 0.25 => 10,
            <= 1 => 30,
            <= 6 => 120,
            <= 24 => 300,
            <= 168 => 1800,
            _ => 3600
        };

        // Fetch wider set of talkers; group by MAC when available for accurate merging
        var candidateTalkers = await query
            .GroupBy(t => t.SourceMac ?? t.SourceIp!)
            .Select(g => new { Key = g.Key, Ip = g.OrderByDescending(t => t.Timestamp).Select(t => t.SourceIp).FirstOrDefault(), Total = g.Sum(t => t.TxBytes + t.RxBytes) })
            .OrderByDescending(g => g.Total)
            .Take(topN * 3)
            .ToListAsync();

        var candidateKeySet = candidateTalkers.Select(t => t.Key).ToHashSet(StringComparer.OrdinalIgnoreCase);

        // Resolve hostnames + icons — build key → canonical name mapping. Keys are MACs or IPs;
        // every address of one MAC resolves to the same client, so its IPv4 and IPv6 traffic merge.
        var clients = await clientDirectory.GetAsync(HttpContext?.RequestAborted ?? CancellationToken.None);
        var keyToName = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        var keyToIcon = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (var key in candidateKeySet)
        {
            if (clients.Resolve(key, null) is not { } c) continue;
            keyToIcon.TryAdd(key, c.Icon);
            if (!c.HasName) continue;
            keyToName.TryAdd(key, c.Name);
            keyToIcon.TryAdd(c.Name, c.Icon);
        }

        // Resolve display names: prefer client name, then most recent IP
        foreach (var t in candidateTalkers)
            keyToName.TryAdd(t.Key, t.Ip ?? t.Key);

        // Merge talkers by resolved display name and pick top N
        var mergedTalkers = candidateTalkers
            .GroupBy(t => keyToName[t.Key], StringComparer.OrdinalIgnoreCase)
            .Select(g => new
            {
                Key = g.Key,
                PrimaryIp = g.Select(x => x.Ip).FirstOrDefault(ip => ip != null && !ip.Contains(':')) ?? g.First().Ip,
                Total = g.Sum(x => x.Total),
                Keys = g.Select(x => x.Key).ToHashSet(StringComparer.OrdinalIgnoreCase)
            })
            .OrderByDescending(g => g.Total)
            .Take(topN)
            .ToList();

        var topKeySet = mergedTalkers.Select(t => t.Key).ToHashSet(StringComparer.OrdinalIgnoreCase);
        var allTopGroupKeys = mergedTalkers.SelectMany(t => t.Keys).ToHashSet(StringComparer.OrdinalIgnoreCase);

        // Fetch raw data for bucketing
        var raw = await query
            .Select(t => new { t.Timestamp, Key = t.SourceMac ?? t.SourceIp!, t.TxBytes, t.RxBytes })
            .ToListAsync();

        var bucketed = raw
            .Select(t => new
            {
                Bucket = SnapToBucket(t.Timestamp, bucketSeconds),
                Key = allTopGroupKeys.Contains(t.Key) ? keyToName.GetValueOrDefault(t.Key, t.Key) : "Other",
                t.TxBytes,
                t.RxBytes
            })
            .GroupBy(t => new { t.Bucket, t.Key })
            .Select(g => new { g.Key.Bucket, g.Key.Key, Tx = g.Sum(x => x.TxBytes), Rx = g.Sum(x => x.RxBytes) })
            .ToList();

        var points = bucketed
            .GroupBy(b => b.Bucket)
            .OrderBy(g => g.Key)
            .Select(g => new TrafficTimelinePointDto(
                g.Key,
                g.Select(x => new TrafficTimelineSeriesDto(x.Key, x.Tx / bucketSeconds, x.Rx / bucketSeconds)).ToList()
            ))
            .ToList();

        long peakBps = 0;
        DateTime? peakTime = null;
        foreach (var pt in points)
        {
            var totalBps = pt.Series.Sum(s => s.TxBytes + s.RxBytes);
            if (totalBps > peakBps)
            {
                peakBps = totalBps;
                peakTime = pt.Timestamp;
            }
        }

        var talkerInfos = mergedTalkers.Select(t => new TopTalkerInfoDto(
            t.PrimaryIp ?? t.Key,
            t.Key == t.PrimaryIp ? null : t.Key,
            keyToIcon.GetValueOrDefault(t.Key) ?? keyToIcon.GetValueOrDefault(t.PrimaryIp ?? "", "unknown"),
            t.Total
        )).ToList();

        return Ok(new TopTalkerTimelineDto(points, talkerInfos, peakBps, peakTime));
    }

    private static DateTime SnapToBucket(DateTime timestamp, int bucketSeconds)
    {
        var epoch = (long)(timestamp - DateTime.UnixEpoch).TotalSeconds;
        var bucket = epoch - (epoch % bucketSeconds);
        return DateTime.UnixEpoch.AddSeconds(bucket);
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

    /// <summary>
    /// Merges protocol strings (e.g. ["TCP","UDP"] → "tcp/udp", ["TCP"] → "tcp").
    /// </summary>
    private static string MergeProtocolStrings(IEnumerable<string?> protocols)
    {
        var distinct = protocols
            .Where(p => !string.IsNullOrEmpty(p))
            .Select(p => p!.ToLowerInvariant())
            .Distinct()
            .OrderBy(p => p)
            .ToList();
        return distinct.Count > 0 ? string.Join("/", distinct) : "unknown";
    }
}
