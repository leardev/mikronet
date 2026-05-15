using System.Text.RegularExpressions;
using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.Extensions.Caching.Memory;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/icons")]
[AllowAnonymous]
public partial class IconsController : ControllerBase
{
    private readonly IHttpClientFactory _httpClientFactory;
    private readonly IMemoryCache _cache;
    private readonly IconService _iconService;
    private static readonly TimeSpan CacheDuration = TimeSpan.FromDays(1);
    private static readonly TimeSpan ResolveCacheDuration = TimeSpan.FromDays(7);

    public IconsController(IHttpClientFactory httpClientFactory, IMemoryCache cache, IconService iconService)
    {
        _httpClientFactory = httpClientFactory;
        _cache = cache;
        _iconService = iconService;
    }

    /// <summary>
    /// Proxy endpoint that fetches and caches favicons via Google's favicon service.
    /// Returns 32px PNG images suitable for dark UI backgrounds.
    /// Usage: GET /api/v1/icons/youtube.com
    /// </summary>
    [HttpGet("{domain}")]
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
    [ResponseCache(Duration = 604800)] // 7 days browser cache
    public async Task<IActionResult> Resolve(string name)
    {
        if (string.IsNullOrWhiteSpace(name) || name.Length > 300)
            return BadRequest();

        var cacheKey = $"icon-resolve:{name.ToLowerInvariant()}";

        if (_cache.TryGetValue(cacheKey, out CachedIcon? cached) && cached != null)
            return File(cached.Data, cached.ContentType);

        var negCacheKey = $"icon-resolve-miss:{name.ToLowerInvariant()}";
        if (_cache.TryGetValue(negCacheKey, out bool _))
            return NotFound();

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

        _cache.Set(negCacheKey, true, ResolveCacheDuration);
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

    private async Task<CachedIcon?> FetchFavicon(string domain)
    {
        var cacheKey = $"favicon:{domain}";

        if (_cache.TryGetValue(cacheKey, out CachedIcon? cached) && cached != null)
            return cached;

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

            var url = $"https://www.google.com/s2/favicons?domain={Uri.EscapeDataString(domain)}&sz=32";
            var response = await client.GetAsync(url);

            if (!response.IsSuccessStatusCode) return null;

            var data = await response.Content.ReadAsByteArrayAsync();
            var contentType = response.Content.Headers.ContentType?.MediaType ?? "image/png";

            if (data.Length > 0)
            {
                var icon = new CachedIcon(data, contentType);
                _cache.Set(cacheKey, icon, CacheDuration);
                return icon;
            }
            return null;
        }
        catch
        {
            return null;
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

    private sealed record CachedIcon(byte[] Data, string ContentType);

    /// <summary>
    /// Clear all cached favicons (both direct and resolved). Requires Admin role.
    /// </summary>
    [HttpDelete("cache")]
    [Authorize(Policy = "Admin")]
    public IActionResult ClearCache()
    {
        if (_cache is MemoryCache mc)
            mc.Compact(1.0);
        _defaultGlobeLoaded = false;
        _defaultGlobeData = null;
        return NoContent();
    }
}
