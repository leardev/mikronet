using System.Text.RegularExpressions;
using System.Text;
using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.Caching.Memory;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/icons")]
public partial class IconsController : ControllerBase
{
    private readonly IHttpClientFactory _httpClientFactory;
    private readonly IMemoryCache _cache;
    private readonly IconService _iconService;
    private readonly AppDbContext _db;
    private static readonly TimeSpan CacheDuration = TimeSpan.FromDays(1);
    private static readonly TimeSpan ResolveCacheDuration = TimeSpan.FromDays(7);
    private static readonly CachedIcon BuiltInFallbackIcon = new(
        Encoding.UTF8.GetBytes("""
            <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32">
              <rect width="32" height="32" rx="8" fill="#0f172a"/>
              <circle cx="16" cy="16" r="9" fill="none" stroke="#9ca3af" stroke-width="2"/>
              <path d="M7 16h18M16 7c3 3.2 3 14.8 0 18M16 7c-3 3.2-3 14.8 0 18" fill="none" stroke="#9ca3af" stroke-width="2" stroke-linecap="round"/>
            </svg>
            """),
        "image/svg+xml");

    public IconsController(IHttpClientFactory httpClientFactory, IMemoryCache cache, IconService iconService, AppDbContext db)
    {
        _httpClientFactory = httpClientFactory;
        _cache = cache;
        _iconService = iconService;
        _db = db;
    }

    /// <summary>
    /// Proxy endpoint that fetches and caches favicons via Google's favicon service.
    /// Returns 32px PNG images suitable for dark UI backgrounds.
    /// Usage: GET /api/v1/icons/youtube.com
    /// </summary>
    [HttpGet("{domain}")]
    [AllowAnonymous]
    [ResponseCache(Duration = 86400)] // 1 day browser cache
    public async Task<IActionResult> GetIcon(string domain)
    {
        // Validate domain format — only allow alphanumeric, dots, hyphens
        if (string.IsNullOrWhiteSpace(domain) ||
            domain.Length > 253 ||
            !domain.All(c => char.IsLetterOrDigit(c) || c == '.' || c == '-'))
        {
            return BadRequest();
        }

        var data = await FetchFavicon(domain);
        if (data == null) return NotFound();
        return File(data.Data, data.ContentType);
    }

    /// <summary>
    /// Unified resolve endpoint: given any name (app name, vendor name, service label),
    /// resolve it to a favicon. Checks: iconDomains → vendorDomains keyword → domain guess.
    /// Usage: GET /api/v1/icons/resolve/Netflix
    /// Usage: GET /api/v1/icons/resolve/Proxmox%20Server%20Solutions%20GmbH
    /// </summary>
    [HttpGet("resolve/{*name}")]
    [AllowAnonymous]
    [ResponseCache(Duration = 604800)] // 7 days browser cache
    public async Task<IActionResult> Resolve(string name)
    {
        if (string.IsNullOrWhiteSpace(name) || name.Length > 300)
            return BadRequest();

        var cacheKey = $"icon-resolve:{name.ToLowerInvariant()}";

        if (_cache.TryGetValue(cacheKey, out CachedIcon? cached) && cached != null)
            return File(cached.Data, cached.ContentType);

        // 1. Try iconDomains (exact app name match)
        var domain = _iconService.GetIconDomain(name);
        if (domain != null)
        {
            var icon = await FetchFavicon(domain);
            if (icon != null)
            {
                _cache.Set(cacheKey, icon, ResolveCacheDuration);
                return File(icon.Data, icon.ContentType);
            }
        }

        // 2. Try vendorDomains (keyword substring match)
        domain = _iconService.GetVendorDomain(name);
        if (domain != null)
        {
            var icon = await FetchFavicon(domain);
            if (icon != null && !IsDefaultFavicon(icon.Data))
            {
                _cache.Set(cacheKey, icon, ResolveCacheDuration);
                return File(icon.Data, icon.ContentType);
            }
        }

        // 3. Try domain guessing from name
        domain = GuessVendorDomain(name);
        if (domain != null)
        {
            var icon = await FetchFavicon(domain);
            if (icon != null && !IsDefaultFavicon(icon.Data))
            {
                _cache.Set(cacheKey, icon, ResolveCacheDuration);
                return File(icon.Data, icon.ContentType);
            }
        }

        // Fallback: return the generic default globe icon so unknown labels
        // like "Other" / "ICMPV6" don't produce noisy 404s in the UI.
        var fallback = await FetchDefaultFavicon();
        if (fallback != null)
        {
            _cache.Set(cacheKey, fallback, ResolveCacheDuration);
            return File(fallback.Data, fallback.ContentType);
        }

        return NotFound();
    }

    // ----------------------------------------------------------------
    //  Domain guessing from vendor name
    // ----------------------------------------------------------------
    [GeneratedRegex(@"\b(inc|corp|co|ltd|llc|gmbh|ag|sa|srl|bv|pty|plc|group|holding|solutions|technology|technologies|electronics|electric|communication|communications|networks|systems|industries|industrial|precision|international|company|server|computing|computer|semiconductor|devices|digital)\b", RegexOptions.IgnoreCase)]
    private static partial Regex VendorNoiseRegex();

    private static string? GuessVendorDomain(string vendor)
    {
        var cleaned = VendorNoiseRegex().Replace(vendor, "");
        cleaned = cleaned.Replace(",", " ").Replace(".", " ").Replace("(", " ").Replace(")", " ");
        var words = cleaned.Split(' ', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
            .Where(w => w.Length > 1)
            .ToArray();

        if (words.Length == 0) return null;
        var guess = words[0].ToLowerInvariant();
        if (guess.Length < 2 || guess.Length > 30) return null;
        return $"{guess}.com";
    }

    // ----------------------------------------------------------------
    //  Favicon fetching (shared by both endpoints)
    // ----------------------------------------------------------------
    private static byte[]? _defaultGlobeData;
    private static bool _defaultGlobeLoaded;

    // Tried in order per domain; falling through to the next provider on a failure/429/empty
    // response spreads load off Google (its rate limit was the main source of 429s) instead of
    // giving up. Only Google is checked against the "unknown domain" placeholder globe — the
    // other two either 404 or return the site's real icon, they don't serve a generic stand-in.
    private static readonly (string Name, Func<string, string> BuildUrl, bool CheckGoogleDefault)[] FaviconProviders =
    [
        ("google", domain => $"https://www.google.com/s2/favicons?domain={Uri.EscapeDataString(domain)}&sz=32", true),
        ("duckduckgo", domain => $"https://icons.duckduckgo.com/ip3/{Uri.EscapeDataString(domain)}.ico", false),
        ("direct", domain => $"https://{domain}/favicon.ico", false),
    ];

    private async Task<CachedIcon?> FetchFavicon(string domain)
    {
        var cacheKey = $"favicon:{domain}";

        if (_cache.TryGetValue(cacheKey, out CachedIcon? cached) && cached != null)
            return cached;

        // L2: persistent DB-backed cache — survives pod restarts/redeploys, so a crash
        // or routine redeploy no longer re-triggers a burst of outbound favicon fetches
        // for domains we've already resolved.
        var dbEntry = await _db.IconCacheEntries.AsNoTracking().FirstOrDefaultAsync(e => e.CacheKey == cacheKey);
        if (dbEntry != null && dbEntry.ExpiresAt > DateTime.UtcNow)
        {
            var dbIcon = new CachedIcon(dbEntry.Data, dbEntry.ContentType);
            _cache.Set(cacheKey, dbIcon, CacheDuration);
            return dbIcon;
        }

        await NativeResolverGate.IconFetch.WaitAsync();
        try
        {
            var client = _httpClientFactory.CreateClient("FaviconProxy");

            // Lazy-load the default globe icon on first call (for default detection)
            if (!_defaultGlobeLoaded)
            {
                try
                {
                    var globeResp = await client.GetAsync(
                        "https://www.google.com/s2/favicons?domain=this-domain-does-not-exist.invalid&sz=32");
                    if (globeResp.IsSuccessStatusCode)
                        _defaultGlobeData = await globeResp.Content.ReadAsByteArrayAsync();
                }
                catch { /* skip default detection if fetch fails */ }
                _defaultGlobeLoaded = true;
            }

            foreach (var provider in FaviconProviders)
            {
                byte[] data;
                string contentType;
                try
                {
                    var response = await client.GetAsync(provider.BuildUrl(domain));
                    if (!response.IsSuccessStatusCode) continue; // 429/404/etc — try the next provider

                    data = await response.Content.ReadAsByteArrayAsync();
                    contentType = response.Content.Headers.ContentType?.MediaType ?? "image/png";
                }
                catch
                {
                    continue; // this provider is unreachable — try the next one
                }

                if (data.Length == 0) continue;
                if (provider.CheckGoogleDefault && IsDefaultFavicon(data)) continue;

                var icon = new CachedIcon(data, contentType);
                _cache.Set(cacheKey, icon, CacheDuration);
                await UpsertDbCacheAsync(cacheKey, data, contentType);
                return icon;
            }

            return null;
        }
        catch
        {
            return null;
        }
        finally
        {
            NativeResolverGate.IconFetch.Release();
        }
    }

    /// <summary>
    /// Writes a fetched icon to the persistent cache table with the configurable TTL
    /// ("retention.iconCache.days", default 30). Best-effort: a concurrent insert from
    /// another throttled request is not an error, the data is cached either way.
    /// </summary>
    private async Task UpsertDbCacheAsync(string cacheKey, byte[] data, string contentType)
    {
        var ttlDaysRaw = await _db.AppSettings
            .Where(s => s.Key == "retention.iconCache.days")
            .Select(s => s.Value)
            .FirstOrDefaultAsync();
        var ttlDays = int.TryParse(ttlDaysRaw, out var parsed) && parsed > 0 ? parsed : 30;
        var expiresAt = DateTime.UtcNow.AddDays(ttlDays);

        var existing = await _db.IconCacheEntries.FirstOrDefaultAsync(e => e.CacheKey == cacheKey);
        if (existing != null)
        {
            existing.Data = data;
            existing.ContentType = contentType;
            existing.FetchedAt = DateTime.UtcNow;
            existing.ExpiresAt = expiresAt;
        }
        else
        {
            _db.IconCacheEntries.Add(new IconCacheEntry
            {
                CacheKey = cacheKey,
                Data = data,
                ContentType = contentType,
                FetchedAt = DateTime.UtcNow,
                ExpiresAt = expiresAt,
            });
        }

        try
        {
            await _db.SaveChangesAsync();
        }
        catch (DbUpdateException)
        {
            // Concurrent insert from another throttled request — already cached, ignore
        }
    }

    /// <summary>
    /// Detect Google's default "globe" favicon (returned for unknown domains).
    /// Compares bytes against the actual default globe fetched on first use.
    /// </summary>
    private static bool IsDefaultFavicon(byte[] data)
    {
        return _defaultGlobeData != null && data.AsSpan().SequenceEqual(_defaultGlobeData);
    }

    private async Task<CachedIcon?> FetchDefaultFavicon()
    {
        if (_defaultGlobeData != null && _defaultGlobeData.Length > 0)
            return new CachedIcon(_defaultGlobeData, "image/png");

        // Triggers lazy default globe loading in FetchFavicon.
        await FetchFavicon("this-domain-does-not-exist.invalid");

        if (_defaultGlobeData != null && _defaultGlobeData.Length > 0)
            return new CachedIcon(_defaultGlobeData, "image/png");

        return BuiltInFallbackIcon;
    }

    private sealed record CachedIcon(byte[] Data, string ContentType);

    /// <summary>
    /// Clear all cached favicons (in-memory + persistent DB cache). Requires Admin role.
    /// </summary>
    [HttpDelete("cache")]
    [Authorize(Policy = "Admin")]
    public async Task<IActionResult> ClearCache()
    {
        if (_cache is MemoryCache mc)
            mc.Compact(1.0);
        _defaultGlobeLoaded = false;
        _defaultGlobeData = null;

        var deleted = await _db.IconCacheEntries.ExecuteDeleteAsync();
        return Ok(new { deleted });
    }

    [HttpGet("cache/stats")]
    [Authorize(Policy = "Admin")]
    public async Task<IActionResult> GetCacheStats()
    {
        var total = await _db.IconCacheEntries.CountAsync();
        var expired = await _db.IconCacheEntries.CountAsync(e => e.ExpiresAt < DateTime.UtcNow);
        return Ok(new { total, expired, valid = total - expired });
    }
}
