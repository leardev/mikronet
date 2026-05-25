using System.Collections.Concurrent;
using System.Net;
using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.Caching.Memory;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/dns")]
[Authorize(Policy = AuthConstants.ViewerPolicy)]
public class DnsController(AppDbContext db, GeoIpService geoIp, IMemoryCache cache) : ControllerBase
{
    // ── GET /api/v1/dns/stats?hours=24 ────────────────────────────────────────
    [HttpGet("stats")]
    public async Task<ActionResult<DnsStatsDto>> Stats([FromQuery] double hours = 24)
    {
        var since = DateTime.UtcNow.AddHours(-hours);
        var q = db.DnsQueries.Where(x => x.Timestamp >= since);

        var total = await q.LongCountAsync();
        var clients = await q.Select(x => x.ClientIp).Distinct().CountAsync();
        var domains = await q.Select(x => x.Domain).Distinct().CountAsync();
        var minutes = Math.Max(1, hours * 60.0);

        return Ok(new DnsStatsDto(total, clients, domains, total / minutes));
    }

    // ── GET /api/v1/dns/top-domains?hours=24&page=1&pageSize=20 ───────────────
    [HttpGet("top-domains")]
    public async Task<ActionResult<DnsPagedResult<DnsTopDomainDto>>> TopDomains(
        [FromQuery] double hours = 24,
        [FromQuery] int page = 1,
        [FromQuery] int pageSize = 50)
    {
        var since = DateTime.UtcNow.AddHours(-hours);

        // Project to anonymous type — EF Core can translate this; record constructors
        // with complex aggregates (LongCount, Distinct.Count) cannot be translated directly.
        var grouped = db.DnsQueries
            .Where(x => x.Timestamp >= since)
            .GroupBy(x => x.Domain)
            .Select(g => new
            {
                Domain = g.Key,
                QueryCount = g.LongCount(),
                ClientCount = g.Select(x => x.ClientIp).Distinct().Count(),
                LastSeen = g.Max(x => x.Timestamp),
            });

        var total = await grouped.LongCountAsync();
        var raw = await grouped
            .OrderByDescending(x => x.QueryCount)
            .Skip((page - 1) * pageSize)
            .Take(pageSize)
            .ToListAsync();

        var items = raw.Select(x => new DnsTopDomainDto(x.Domain, x.QueryCount, x.ClientCount, x.LastSeen)).ToList();
        return Ok(new DnsPagedResult<DnsTopDomainDto>(items, total, page, pageSize));
    }

    // ── GET /api/v1/dns/top-clients?hours=24 ─────────────────────────────────
    [HttpGet("top-clients")]
    public async Task<ActionResult<DnsPagedResult<DnsTopClientDto>>> TopClients(
        [FromQuery] double hours = 24,
        [FromQuery] int page = 1,
        [FromQuery] int pageSize = 20)
    {
        var since = DateTime.UtcNow.AddHours(-hours);
        var grouped = db.DnsQueries
            .Where(x => x.Timestamp >= since)
            .GroupBy(x => x.ClientIp)
            .Select(g => new
            {
                ClientIp = g.Key,
                QueryCount = g.LongCount(),
                DomainCount = g.Select(x => x.Domain).Distinct().Count(),
                LastSeen = g.Max(x => x.Timestamp),
            });

        var total = await grouped.LongCountAsync();
        var raw = await grouped
            .OrderByDescending(x => x.QueryCount)
            .Skip((page - 1) * pageSize)
            .Take(pageSize)
            .ToListAsync();

        var items = raw.Select(x => new DnsTopClientDto(x.ClientIp, x.QueryCount, x.DomainCount, x.LastSeen)).ToList();
        return Ok(new DnsPagedResult<DnsTopClientDto>(items, total, page, pageSize));
    }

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
            q = q.Where(x => x.ClientIp == client);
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

        // Pull raw rows first — nested GroupBy inside GroupBy projection cannot be SQL-translated.
        var rows = await db.DnsQueries
            .Where(x => x.Timestamp >= since && x.ClientIp == client)
            .Select(x => new { x.Domain, x.QueryType, x.Timestamp })
            .ToListAsync();

        var items = rows
            .GroupBy(x => x.Domain)
            .Select(g => new DnsClientDomainDto(
                g.Key,
                g.LongCount(),
                g.GroupBy(x => x.QueryType).OrderByDescending(t => t.LongCount()).Select(t => t.Key).First(),
                g.Max(x => x.Timestamp)))
            .OrderByDescending(x => x.QueryCount)
            .Take(pageSize)
            .ToList();

        return Ok(items);
    }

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
            if (c.IpAddress != null) map.TryAdd(c.IpAddress, c.Name);
            if (c.LinkLocalIpv6 != null) map.TryAdd(c.LinkLocalIpv6, c.Name);
            if (c.Ipv6Address != null)
                foreach (var addr in c.Ipv6Address.Split(',', StringSplitOptions.RemoveEmptyEntries))
                    map.TryAdd(addr.Trim(), c.Name);
        }

        return Ok(map);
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
