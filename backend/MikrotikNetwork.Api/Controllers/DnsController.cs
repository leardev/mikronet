using System.Collections.Concurrent;
using System.Net;
using System.Runtime.CompilerServices;
using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.AspNetCore.Http;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.Caching.Memory;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/dns")]
[Authorize(Policy = AuthConstants.ViewerPolicy)]
public class DnsController(
    AppDbContext db,
    GeoIpService geoIp,
    IMemoryCache cache,
    CredentialProtectionService credentials,
    ILogger<DnsController> logger) : ControllerBase
{
    private const string LiveNeighborNameCacheKey = "dns:client-names:live-neighbors";

    // ── GET /api/v1/dns/stats?hours=24 ────────────────────────────────────────
    [HttpGet("stats")]
    public async Task<ActionResult<DnsStatsDto>> Stats([FromQuery] double hours = 24)
    {
        // Round hours to nearest int for cache key bucketing
        var cacheKey = $"dns:stats:{(int)hours}h";
        if (cache.TryGetValue(cacheKey, out DnsStatsDto? cached))
            return Ok(cached);

        var since = DateTime.UtcNow.AddHours(-hours);

        // COUNT(DISTINCT ClientIp)/COUNT(DISTINCT Domain) in one pass forces Postgres into a
        // sort-based multi-distinct plan (measured: 4.0s on prod at hours=168/~3.4M rows).
        // Three independent subqueries let it pick a cheap HashAggregate per column off the
        // existing covering index instead (measured: 1.55s for the same window).
        var row = await db.Database
            .SqlQuery<DnsStatsCounts>($"""
                SELECT
                    (SELECT COUNT(*) FROM "DnsQueries" WHERE "Timestamp" >= {since})::bigint AS "Total",
                    (SELECT COUNT(*) FROM (SELECT "ClientIp" FROM "DnsQueries" WHERE "Timestamp" >= {since} GROUP BY "ClientIp") x)::int AS "Clients",
                    (SELECT COUNT(*) FROM (SELECT "Domain" FROM "DnsQueries" WHERE "Timestamp" >= {since} GROUP BY "Domain") y)::int AS "Domains"
                """)
            .FirstAsync();

        var minutes = Math.Max(1, hours * 60.0);
        var result = new DnsStatsDto(row.Total, row.Clients, row.Domains, row.Total / minutes);
        cache.Set(cacheKey, result, TimeSpan.FromSeconds(30));
        return Ok(result);
    }

    private record DnsStatsCounts(long Total, int Clients, int Domains);

    // ── GET /api/v1/dns/top-domains?hours=24&page=1&pageSize=20 ───────────────
    [HttpGet("top-domains")]
    public async Task<ActionResult<DnsPagedResult<DnsTopDomainDto>>> TopDomains(
        [FromQuery] double hours = 24,
        [FromQuery] int page = 1,
        [FromQuery] int pageSize = 50)
    {
        var since = DateTime.UtcNow.AddHours(-hours);
        var offset = (page - 1) * pageSize;

        // COUNT(DISTINCT "ClientIp") directly under GROUP BY "Domain" forces Postgres into a
        // disk-spilling per-group sort (measured: 352ms -> 115ms on prod after this rewrite).
        // Aggregating to the (Domain, ClientIp) grain first lets it use two cheap HashAggregates
        // instead. COUNT(*) OVER() folds the pagination total into the same scan.
        var rows = await db.Database
            .SqlQuery<TopDomainRow>($"""
                WITH pairs AS (
                    SELECT "Domain", "ClientIp", COUNT(*) AS cnt, MAX("Timestamp") AS last_seen
                    FROM "DnsQueries"
                    WHERE "Timestamp" >= {since}
                    GROUP BY "Domain", "ClientIp"
                ),
                per_domain AS (
                    SELECT "Domain",
                           CAST(SUM(cnt) AS BIGINT) AS "QueryCount",
                           CAST(COUNT(*) AS INTEGER) AS "ClientCount",
                           MAX(last_seen) AS "LastSeen"
                    FROM pairs
                    GROUP BY "Domain"
                )
                SELECT "Domain", "QueryCount", "ClientCount", "LastSeen",
                       CAST(COUNT(*) OVER () AS BIGINT) AS "TotalCount"
                FROM per_domain
                ORDER BY "QueryCount" DESC
                LIMIT {pageSize} OFFSET {offset}
                """)
            .ToListAsync();

        var total = rows.Count > 0 ? rows[0].TotalCount : 0;
        var items = rows.Select(r => new DnsTopDomainDto(r.Domain, r.QueryCount, r.ClientCount, r.LastSeen)).ToList();
        return Ok(new DnsPagedResult<DnsTopDomainDto>(items, total, page, pageSize));
    }

    private record TopDomainRow(string Domain, long QueryCount, int ClientCount, DateTime LastSeen, long TotalCount);

    // ── GET /api/v1/dns/top-clients?hours=24 ─────────────────────────────────
    /// <summary>
    /// Top DNS clients, merged per device: a host that resolves over IPv4, a global IPv6 and its
    /// fe80:: link-local address is one row, not three. Addresses lists every IP that was merged,
    /// most important first, so the drill-down endpoints can be queried with all of them.
    /// </summary>
    [HttpGet("top-clients")]
    public async Task<ActionResult<DnsPagedResult<DnsTopClientDto>>> TopClients(
        [FromQuery] double hours = 24,
        [FromQuery] int page = 1,
        [FromQuery] int pageSize = 20)
    {
        var since = DateTime.UtcNow.AddHours(-hours);

        // Aggregate to (ClientIp, Domain) first instead of COUNT(DISTINCT "Domain") under
        // GROUP BY "ClientIp". Distinct client IPs number in the hundreds at most, so the
        // device merge and paging happen in memory.
        var perIp = await db.Database
            .SqlQuery<TopClientIpRow>($"""
                WITH pairs AS (
                    SELECT "ClientIp", "Domain", COUNT(*) AS cnt, MAX("Timestamp") AS last_seen
                    FROM "DnsQueries"
                    WHERE "Timestamp" >= {since}
                    GROUP BY "ClientIp", "Domain"
                )
                SELECT "ClientIp",
                       CAST(SUM(cnt) AS BIGINT) AS "QueryCount",
                       CAST(COUNT(*) AS INTEGER) AS "DomainCount",
                       MAX(last_seen) AS "LastSeen"
                FROM pairs
                GROUP BY "ClientIp"
                """)
            .ToListAsync();

        var deviceOf = await BuildIpToDeviceMapAsync();
        var groups = perIp
            .GroupBy(r => TryNormalizeIpKey(r.ClientIp, out var ip) && deviceOf.TryGetValue(ip, out var device)
                ? device.Key
                : r.ClientIp)
            .ToList();

        // A device's distinct-domain count is the union across its addresses, not the sum
        var mergedIps = groups.Where(g => g.Count() > 1).SelectMany(g => g.Select(r => r.ClientIp)).ToList();
        var domainsByIp = mergedIps.Count == 0
            ? Enumerable.Empty<string>().ToLookup(x => x, x => x)
            : (await db.DnsQueries
                .Where(q => q.Timestamp >= since && mergedIps.Contains(q.ClientIp))
                .Select(q => new { q.ClientIp, q.Domain })
                .Distinct()
                .ToListAsync())
                .ToLookup(x => x.ClientIp, x => x.Domain);

        var merged = groups.Select(g =>
        {
            var rows = g.ToList();
            var device = TryNormalizeIpKey(rows[0].ClientIp, out var first) && deviceOf.TryGetValue(first, out var d) ? d : null;
            // The device's own IPv4 leads (it is the stable, recognisable address), then by volume
            var addresses = rows
                .OrderByDescending(r => device != null && TryNormalizeIpKey(r.ClientIp, out var ip) && ip == device.Ipv4)
                .ThenByDescending(r => r.QueryCount)
                .Select(r => r.ClientIp)
                .ToList();
            var domainCount = rows.Count == 1
                ? rows[0].DomainCount
                : rows.SelectMany(r => domainsByIp[r.ClientIp]).Distinct().Count();
            return new DnsTopClientDto(addresses[0], rows.Sum(r => r.QueryCount), domainCount, rows.Max(r => r.LastSeen), addresses);
        })
            .OrderByDescending(c => c.QueryCount)
            .ThenBy(c => c.ClientIp)
            .ToList();

        var items = merged.Skip((Math.Max(page, 1) - 1) * pageSize).Take(pageSize).ToList();
        return Ok(new DnsPagedResult<DnsTopClientDto>(items, merged.Count, page, pageSize));
    }

    private record TopClientIpRow(string ClientIp, long QueryCount, int DomainCount, DateTime LastSeen);

    private sealed record DeviceAddresses(string Key, string? Ipv4);

    /// <summary>Every known address (IPv4, global IPv6, link-local IPv6) → the client it belongs to.</summary>
    private async Task<Dictionary<string, DeviceAddresses>> BuildIpToDeviceMapAsync()
    {
        var clients = await db.Clients
            .Select(c => new { c.MacAddress, c.IpAddress, c.Ipv6Address, c.LinkLocalIpv6 })
            .ToListAsync();

        var map = new Dictionary<string, DeviceAddresses>(StringComparer.OrdinalIgnoreCase);
        foreach (var c in clients)
        {
            var ipv4 = TryNormalizeIpKey(c.IpAddress, out var ip4) ? ip4 : null;
            var device = new DeviceAddresses(c.MacAddress.ToUpperInvariant(), ipv4);
            if (ipv4 != null) map.TryAdd(ipv4, device);
            if (TryNormalizeIpKey(c.LinkLocalIpv6, out var ll6)) map.TryAdd(ll6, device);
            if (c.Ipv6Address != null)
                foreach (var addr in c.Ipv6Address.Split(',', StringSplitOptions.RemoveEmptyEntries))
                    if (TryNormalizeIpKey(addr, out var ip6)) map.TryAdd(ip6, device);
        }
        return map;
    }

    /// <summary>The client filter accepts one address or a comma-separated list (a merged device).</summary>
    private static List<string> ParseClientList(string client) =>
        client.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .Take(64)
            .ToList();

    // ── GET /api/v1/dns/queries?hours=24&page=1&pageSize=50&client=x&domain=x ─
    [HttpGet("queries")]
    public async Task<ActionResult<DnsPagedResult<DnsQueryDto>>> Queries(
        [FromQuery] double hours = 24,
        [FromQuery] int page = 1,
        [FromQuery] int pageSize = 50,
        [FromQuery] string? client = null,
        [FromQuery] string? domain = null,
        [FromQuery] string? type = null)
    {
        var since = DateTime.UtcNow.AddHours(-hours);
        var q = db.DnsQueries.Where(x => x.Timestamp >= since);

        if (!string.IsNullOrWhiteSpace(client))
        {
            var clientIps = ParseClientList(client);
            q = q.Where(x => clientIps.Contains(x.ClientIp));
        }
        if (!string.IsNullOrWhiteSpace(domain))
            q = q.Where(x => EF.Functions.ILike(x.Domain, $"%{domain}%"));
        if (!string.IsNullOrWhiteSpace(type))
            q = q.Where(x => x.QueryType == type.ToUpperInvariant());

        var total = await q.LongCountAsync();
        var items = await q
            .OrderByDescending(x => x.Timestamp)
            .Skip((page - 1) * pageSize)
            .Take(pageSize)
            .Select(x => new DnsQueryDto(x.Id, x.Timestamp, x.ClientIp, x.Domain, x.QueryType))
            .ToListAsync();

        return Ok(new DnsPagedResult<DnsQueryDto>(items, total, page, pageSize));
    }

    // ── GET /api/v1/dns/domain-clients?domain=x&hours=24 ─────────────────────
    [HttpGet("domain-clients")]
    public async Task<ActionResult<IReadOnlyList<DnsDomainClientDto>>> DomainClients(
        [FromQuery] string domain,
        [FromQuery] double hours = 24)
    {
        var since = DateTime.UtcNow.AddHours(-hours);
        var raw = await db.DnsQueries
            .Where(x => x.Timestamp >= since && x.Domain == domain)
            .GroupBy(x => x.ClientIp)
            .Select(g => new { ClientIp = g.Key, Count = g.LongCount(), Last = g.Max(x => x.Timestamp) })
            .OrderByDescending(x => x.Count)
            .ToListAsync();

        var items = raw.Select(x => new DnsDomainClientDto(x.ClientIp, x.Count, x.Last)).ToList();
        return Ok(items);
    }

    // ── GET /api/v1/dns/client-domains?client=x&hours=24 ─────────────────────
    [HttpGet("client-domains")]
    public async Task<ActionResult<IReadOnlyList<DnsClientDomainDto>>> ClientDomains(
        [FromQuery] string client,
        [FromQuery] double hours = 24,
        [FromQuery] int pageSize = 50)
    {
        var since = DateTime.UtcNow.AddHours(-hours);
        var clientIps = ParseClientList(client);
        if (clientIps.Count == 0) return Ok(Array.Empty<DnsClientDomainDto>());

        // Aggregate to (Domain, QueryType) in Postgres and rank the top query type per domain
        // via a window function, instead of pulling every raw row for the client into app memory
        // just to compute this in C# — a busy client can have 90k+ rows in a 24h window.
        // One parameter per address keeps this portable (no Postgres-only ANY(array))
        var inList = string.Join(", ", clientIps.Select((_, i) => $"{{{i + 2}}}"));
        var sql = FormattableStringFactory.Create($$"""
                WITH pairs AS (
                    SELECT "Domain", "QueryType", COUNT(*) AS cnt, MAX("Timestamp") AS last_seen
                    FROM "DnsQueries"
                    WHERE "Timestamp" >= {0} AND "ClientIp" IN ({{inList}})
                    GROUP BY "Domain", "QueryType"
                ),
                ranked AS (
                    SELECT *, ROW_NUMBER() OVER (PARTITION BY "Domain" ORDER BY cnt DESC, "QueryType") AS "Rank"
                    FROM pairs
                ),
                domain_totals AS (
                    SELECT "Domain", CAST(SUM(cnt) AS BIGINT) AS "QueryCount", MAX(last_seen) AS "LastSeen"
                    FROM pairs GROUP BY "Domain"
                )
                SELECT d."Domain", d."QueryCount", r."QueryType" AS "TopQueryType", d."LastSeen"
                FROM domain_totals d
                JOIN ranked r ON r."Domain" = d."Domain" AND r."Rank" = 1
                ORDER BY d."QueryCount" DESC
                LIMIT {1}
                """, [since, pageSize, .. clientIps]);
        var rows = await db.Database.SqlQuery<ClientDomainRow>(sql).ToListAsync();

        var items = rows.Select(r => new DnsClientDomainDto(r.Domain, r.QueryCount, r.TopQueryType, r.LastSeen)).ToList();
        return Ok(items);
    }

    private record ClientDomainRow(string Domain, long QueryCount, string TopQueryType, DateTime LastSeen);

    // ── GET /api/v1/dns/query-types?hours=24 ─────────────────────────────────
    [HttpGet("query-types")]
    public async Task<ActionResult<IReadOnlyList<object>>> QueryTypes([FromQuery] double hours = 24)
    {
        var since = DateTime.UtcNow.AddHours(-hours);
        var items = await db.DnsQueries
            .Where(x => x.Timestamp >= since)
            .GroupBy(x => x.QueryType)
            .Select(g => new { Type = g.Key, Count = g.LongCount() })
            .OrderByDescending(x => x.Count)
            .ToListAsync();

        return Ok(items);
    }

    // ── GET /api/v1/dns/client-names ──────────────────────────────────
    // Returns a map of known client IP → display name / hostname from the Clients table.
    // Covers IPv4, non-link-local IPv6 (from Ipv6Address), and link-local IPv6 (fe80::).
    // Also includes fallback names from RouterOS /ip/neighbor entries persisted as TopologyLinks.
    [HttpGet("client-names")]
    public async Task<ActionResult<Dictionary<string, string>>> ClientNames()
    {
        var clients = await db.Clients
            .Where(c => (c.DisplayName != null || c.Hostname != null))
            .Select(c => new { c.IpAddress, c.Ipv6Address, c.LinkLocalIpv6, Name = c.DisplayName ?? c.Hostname })
            .ToListAsync();

        var map = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (var c in clients)
        {
            if (c.Name == null) continue;
            if (TryNormalizeIpKey(c.IpAddress, out var ip4)) map.TryAdd(ip4, c.Name);
            if (TryNormalizeIpKey(c.LinkLocalIpv6, out var ll6)) map.TryAdd(ll6, c.Name);
            if (c.Ipv6Address != null)
                foreach (var addr in c.Ipv6Address.Split(',', StringSplitOptions.RemoveEmptyEntries))
                    if (TryNormalizeIpKey(addr, out var ip6)) map.TryAdd(ip6, c.Name);
        }

        // Fallback for link-local or static endpoints that only appear in /ip/neighbor.
        // Keep Clients-table entries authoritative via TryAdd (no overwrite).
        var neighbors = await db.TopologyLinks
            .Where(t => t.RemoteIp != null && t.RemoteIdentity != null)
            .Select(t => new { t.RemoteIp, t.RemoteIdentity })
            .ToListAsync();

        foreach (var n in neighbors)
        {
            if (!TryNormalizeIpKey(n.RemoteIp, out var ip)) continue;
            var identity = n.RemoteIdentity?.Trim();
            if (string.IsNullOrWhiteSpace(identity)) continue;
            map.TryAdd(ip, identity);
        }

        // Last-resort fallback: poll live /ip/neighbor directly.
        // This covers cases where DNS logs appear before topology/ARP persistence catches up.
        var liveNeighborMap = await cache.GetOrCreateAsync(LiveNeighborNameCacheKey, async entry =>
        {
            entry.AbsoluteExpirationRelativeToNow = TimeSpan.FromSeconds(30);
            return await BuildLiveNeighborNameMapAsync(HttpContext?.RequestAborted ?? CancellationToken.None);
        }) ?? [];

        foreach (var kv in liveNeighborMap)
            map.TryAdd(kv.Key, kv.Value);

        return Ok(map);
    }

    private async Task<Dictionary<string, string>> BuildLiveNeighborNameMapAsync(CancellationToken ct)
    {
        var result = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        var knownNamesByMac = await BuildKnownNamesByMacAsync(ct);

        var devices = await db.Devices
            .Where(d => d.DeviceType == Models.DeviceType.RouterOsRouter || d.DeviceType == Models.DeviceType.RouterOsSwitch)
            .Select(d => new { d.Host, d.Port, d.Username, d.EncryptedPassword })
            .ToListAsync(ct);

        foreach (var d in devices)
        {
            try
            {
                var password = credentials.Unprotect(d.EncryptedPassword);
                if (string.IsNullOrWhiteSpace(password))
                    continue;

                using var client = await RouterOsClient.ConnectAsync(d.Host, d.Port, TimeSpan.FromSeconds(5), ct);
                await client.LoginAsync(d.Username, password, ct);
                var neighbors = await client.ExecuteAsync("/ip/neighbor/print", ct);
                var macToName = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);

                foreach (var n in neighbors)
                {
                    var rawIp = GetRowValue(n, "address", "address6", "ip-address", "remote-address");
                    var mac = GetRowValue(n, "mac-address", "mac", "remote-mac");
                    var identity = GetRowValue(n, "identity", "host-name", "name");
                    var platform = GetRowValue(n, "platform", "system-description");

                    var name = !string.IsNullOrWhiteSpace(identity) ? identity!.Trim()
                        : !string.IsNullOrWhiteSpace(platform) ? platform!.Trim()
                        : !string.IsNullOrWhiteSpace(mac) && knownNamesByMac.TryGetValue(mac.Trim().ToUpperInvariant(), out var byMacName) ? byMacName
                        : null;

                    if (string.IsNullOrWhiteSpace(name))
                        continue;

                    if (TryNormalizeIpKey(rawIp, out var ip))
                        result.TryAdd(ip, name);

                    if (!string.IsNullOrWhiteSpace(mac))
                        macToName.TryAdd(mac.Trim().ToUpperInvariant(), name);
                }

                // Some hosts (especially mobile clients) only expose link-local IPv6 in ND.
                // Use MAC correlation to project /ip/neighbor identity onto /ipv6/neighbor address.
                try
                {
                    var nd = await client.ExecuteAsync("/ipv6/neighbor/print", ct);
                    foreach (var row in nd)
                    {
                        var ndIpRaw = GetRowValue(row, "address", "address6", "ip-address", "dst-address");
                        var ndMacRaw = GetRowValue(row, "mac-address", "mac", "lladdr");
                        var ndHostName = GetRowValue(row, "host-name", "host", "dns-name", "identity", "name");
                        var ndIdentity = GetRowValue(row, "identity", "name");
                        var ndStatus = GetRowValue(row, "status", "state");

                        if (ndStatus == "failed" || ndStatus == "noarp")
                            continue;
                        if (!TryNormalizeIpKey(ndIpRaw, out var ndIp))
                            continue;

                        // Prefer direct host name/identity from ND row if present.
                        var name = !string.IsNullOrWhiteSpace(ndHostName) ? ndHostName!.Trim()
                            : !string.IsNullOrWhiteSpace(ndIdentity) ? ndIdentity!.Trim()
                            : null;

                        if (string.IsNullOrWhiteSpace(name))
                        {
                            if (string.IsNullOrWhiteSpace(ndMacRaw))
                                continue;
                            var ndMac = ndMacRaw.Trim().ToUpperInvariant();
                            if (!macToName.TryGetValue(ndMac, out name) && !knownNamesByMac.TryGetValue(ndMac, out name))
                                continue;
                        }

                        result.TryAdd(ndIp, name);
                    }
                }
                catch (Exception ex)
                {
                    logger.LogDebug(ex, "DNS client-name ND correlation failed for {Host}:{Port}", d.Host, d.Port);
                }
            }
            catch (Exception ex)
            {
                logger.LogDebug(ex, "DNS client-name live neighbor lookup failed for {Host}:{Port}", d.Host, d.Port);
            }
        }

        return result;
    }

    private async Task<Dictionary<string, string>> BuildKnownNamesByMacAsync(CancellationToken ct)
    {
        var map = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);

        var clients = await db.Clients
            .Where(c => c.MacAddress != null && (c.DisplayName != null || c.Hostname != null))
            .Select(c => new { c.MacAddress, Name = c.DisplayName ?? c.Hostname })
            .ToListAsync(ct);

        foreach (var c in clients)
        {
            if (string.IsNullOrWhiteSpace(c.MacAddress) || string.IsNullOrWhiteSpace(c.Name))
                continue;
            map.TryAdd(c.MacAddress.Trim().ToUpperInvariant(), c.Name!);
        }

        var arp = await db.ArpEntries
            .Where(a => a.MacAddress != null && a.Hostname != null)
            .Select(a => new { a.MacAddress, a.Hostname })
            .ToListAsync(ct);

        foreach (var a in arp)
        {
            if (string.IsNullOrWhiteSpace(a.MacAddress) || string.IsNullOrWhiteSpace(a.Hostname))
                continue;
            map.TryAdd(a.MacAddress.Trim().ToUpperInvariant(), a.Hostname!);
        }

        return map;
    }

    private static string? GetRowValue(IReadOnlyDictionary<string, string> row, params string[] keys)
    {
        foreach (var key in keys)
        {
            if (row.TryGetValue(key, out var value) && !string.IsNullOrWhiteSpace(value))
                return value;
        }

        foreach (var kv in row)
        {
            foreach (var key in keys)
            {
                if (string.Equals(kv.Key, key, StringComparison.OrdinalIgnoreCase)
                    && !string.IsNullOrWhiteSpace(kv.Value))
                    return kv.Value;
            }
        }

        return null;
    }

    private static bool TryNormalizeIpKey(string? rawIp, out string normalized)
    {
        normalized = string.Empty;
        if (string.IsNullOrWhiteSpace(rawIp)) return false;

        var trimmed = rawIp.Trim();

        // RouterOS can return addresses with CIDR or zone suffixes in some tables.
        var slashIdx = trimmed.IndexOf('/');
        if (slashIdx > 0)
            trimmed = trimmed[..slashIdx];

        var scopeIdx = trimmed.IndexOf('%');
        if (scopeIdx > 0)
            trimmed = trimmed[..scopeIdx];

        if (trimmed.StartsWith("[") && trimmed.EndsWith("]") && trimmed.Length > 2)
            trimmed = trimmed[1..^1];

        if (!IPAddress.TryParse(trimmed, out var ip)) return false;
        normalized = ip.ToString().ToLowerInvariant();
        return true;
    }

    // ── GET /api/v1/dns/domain-info?domain={domain} ───────────────────────────
    // Resolves a queried domain name to IP(s) and returns GeoIP + ASN info.
    // Results are cached for 1 hour to avoid repeated DNS resolution.
    [HttpGet("domain-info")]
    public async Task<ActionResult<DnsDomainInfoDto>> DomainInfo([FromQuery] string domain)
    {
        if (string.IsNullOrWhiteSpace(domain)) return BadRequest();

        var cacheKey = $"dns-domain-info:{domain.ToLowerInvariant()}";
        if (cache.TryGetValue(cacheKey, out DnsDomainInfoDto? cached))
            return cached == null ? NoContent() : Ok(cached);

        DnsDomainInfoDto? result = null;
        try
        {
            var addresses = await Dns.GetHostAddressesAsync(domain);
            foreach (var addr in addresses)
            {
                var geo = geoIp.Lookup(addr.ToString());
                if (geo != null)
                {
                    result = new DnsDomainInfoDto(
                        geo.CountryCode ?? string.Empty,
                        geo.CountryName ?? string.Empty,
                        geo.AsName ?? string.Empty,
                        geo.AsDomain ?? string.Empty);
                    break;
                }
            }
        }
        catch
        {
            // DNS resolution failed — cache null briefly so we don't hammer again
        }

        cache.Set(cacheKey, result, TimeSpan.FromHours(1));
        return result == null ? NoContent() : Ok(result);
    }
}
