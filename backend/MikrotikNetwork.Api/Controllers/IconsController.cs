using System.Collections.Concurrent;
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
    private readonly IServiceScopeFactory _scopeFactory;
    private static readonly TimeSpan CacheDuration = TimeSpan.FromDays(1);
    // "This domain has no icon" is cached too: most hostnames seen in traffic (PTR names, cloud
    // instance names, internal hosts) have none, and without this every page view re-ran the full
    // provider chain for each of them, seconds per name.
    private static readonly TimeSpan MissingCacheDuration = TimeSpan.FromDays(1);
    // When no provider answered at all the network may simply be down — retry sooner, don't persist
    private static readonly TimeSpan UnreachableCacheDuration = TimeSpan.FromMinutes(10);
    private static readonly CachedIcon MissingIcon = new([], "");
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

    public IconsController(IHttpClientFactory httpClientFactory, IMemoryCache cache, IconService iconService, AppDbContext db, IServiceScopeFactory scopeFactory)
    {
        _httpClientFactory = httpClientFactory;
        _cache = cache;
        _iconService = iconService;
        _db = db;
        _scopeFactory = scopeFactory;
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

    private sealed class InFlightFetch
    {
        public required Task<CachedIcon?> Task { get; init; }
        public required CancellationTokenSource Cts { get; init; }
        public int Waiters;
    }

    /// <summary>
    /// Fetches in progress, keyed by cache key. Concurrent requests for the same icon share one
    /// upstream lookup, and the lookup is cancelled once every request waiting on it has gone —
    /// navigating away from a page full of icons no longer leaves their fetches holding the gate.
    /// </summary>
    private static readonly ConcurrentDictionary<string, InFlightFetch> InFlight = new();
    private static readonly object InFlightLock = new();

    private async Task<CachedIcon?> FetchFavicon(string domain)
    {
        var cacheKey = $"favicon:{domain}";
        var requestAborted = HttpContext?.RequestAborted ?? CancellationToken.None;

        if (_cache.TryGetValue(cacheKey, out CachedIcon? cached) && cached != null)
            return ReferenceEquals(cached, MissingIcon) ? null : cached;

        // L2: persistent DB-backed cache — survives pod restarts/redeploys, so a crash
        // or routine redeploy no longer re-triggers a burst of outbound favicon fetches
        // for domains we've already resolved. An empty row records "no icon exists".
        var dbEntry = await _db.IconCacheEntries.AsNoTracking().FirstOrDefaultAsync(e => e.CacheKey == cacheKey, requestAborted);
        if (dbEntry != null && dbEntry.ExpiresAt > DateTime.UtcNow)
        {
            if (dbEntry.Data.Length == 0)
            {
                _cache.Set(cacheKey, MissingIcon, dbEntry.ExpiresAt - DateTime.UtcNow);
                return null;
            }
            var dbIcon = new CachedIcon(dbEntry.Data, dbEntry.ContentType);
            _cache.Set(cacheKey, dbIcon, CacheDuration);
            return dbIcon;
        }

        InFlightFetch fetch;
        lock (InFlightLock)
        {
            // A finished entry can linger for a moment before it removes itself — never join one
            if (!InFlight.TryGetValue(cacheKey, out fetch!) || fetch.Task.IsCompleted)
            {
                var cts = new CancellationTokenSource();
                fetch = new InFlightFetch
                {
                    Cts = cts,
                    Task = FetchUpstreamAsync(domain, cacheKey, _httpClientFactory, _cache, _scopeFactory, cts.Token),
                };
                InFlight[cacheKey] = fetch;
            }
            fetch.Waiters++;
        }

        try
        {
            return await fetch.Task.WaitAsync(requestAborted);
        }
        catch (OperationCanceledException)
        {
            return null; // this request (or every request) went away
        }
        finally
        {
            lock (InFlightLock)
            {
                if (--fetch.Waiters == 0 && !fetch.Task.IsCompleted)
                    fetch.Cts.Cancel();
            }
        }
    }

    /// <summary>The upstream provider chain. Runs once per icon no matter how many requests want it.</summary>
    private static async Task<CachedIcon?> FetchUpstreamAsync(
        string domain, string cacheKey, IHttpClientFactory httpClientFactory, IMemoryCache cache,
        IServiceScopeFactory scopeFactory, CancellationToken ct)
    {
        try
        {
            await NativeResolverGate.IconFetch.WaitAsync(ct);
            try
            {
                var client = httpClientFactory.CreateClient("FaviconProxy");

                // Lazy-load the default globe icon on first call (for default detection)
                if (!_defaultGlobeLoaded)
                {
                    try
                    {
                        var globeResp = await client.GetAsync(
                            "https://www.google.com/s2/favicons?domain=this-domain-does-not-exist.invalid&sz=32", ct);
                        if (globeResp.IsSuccessStatusCode)
                            _defaultGlobeData = await globeResp.Content.ReadAsByteArrayAsync(ct);
                    }
                    catch (Exception) when (!ct.IsCancellationRequested) { /* skip default detection if fetch fails */ }
                    _defaultGlobeLoaded = true;
                }

                var anyProviderAnswered = false;
                foreach (var provider in FaviconProviders)
                {
                    if (provider.Name == "direct" && !MightServeOwnFavicon(domain)) continue;

                    byte[] data;
                    string contentType;
                    try
                    {
                        var response = await client.GetAsync(provider.BuildUrl(domain), ct);
                        anyProviderAnswered = true;
                        if (!response.IsSuccessStatusCode) continue; // 429/404/etc — try the next provider

                        data = await response.Content.ReadAsByteArrayAsync(ct);
                        contentType = response.Content.Headers.ContentType?.MediaType ?? "image/png";
                    }
                    catch (Exception) when (!ct.IsCancellationRequested)
                    {
                        continue; // this provider is unreachable — try the next one
                    }

                    if (data.Length == 0) continue;
                    if (provider.CheckGoogleDefault && IsDefaultFavicon(data)) continue;

                    var icon = new CachedIcon(data, contentType);
                    cache.Set(cacheKey, icon, CacheDuration);
                    await UpsertDbCacheAsync(scopeFactory, cacheKey, data, contentType, missing: false);
                    return icon;
                }

                if (anyProviderAnswered)
                {
                    // A provider answered and none had an icon: a real verdict, keep it for a day
                    cache.Set(cacheKey, MissingIcon, MissingCacheDuration);
                    await UpsertDbCacheAsync(scopeFactory, cacheKey, [], "", missing: true);
                }
                else
                {
                    cache.Set(cacheKey, MissingIcon, UnreachableCacheDuration);
                }
                return null;
            }
            finally
            {
                NativeResolverGate.IconFetch.Release();
            }
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested)
        {
            return null; // abandoned by every requester: nothing is cached, the next request retries
        }
        catch
        {
            return null;
        }
        finally
        {
            lock (InFlightLock)
            {
                // The source is not disposed: a departing requester may still Cancel() it, and it
                // holds no timer or unmanaged state worth releasing early
                if (InFlight.TryGetValue(cacheKey, out var entry) && entry.Cts.Token == ct)
                    InFlight.TryRemove(cacheKey, out _);
            }
        }
    }

    [GeneratedRegex(@"\d{1,3}[-.]\d{1,3}[-.]\d{1,3}[-.]\d{1,3}")]
    private static partial Regex EmbeddedIpRegex();

    private static readonly string[] NoWebsiteSuffixes =
    [
        // Private / internal namespaces
        ".loc", ".local", ".lan", ".internal", ".int", ".home", ".home.arpa", ".localdomain", ".arpa", ".invalid",
        // Infrastructure names that never host a site of their own
        ".compute.amazonaws.com", ".cloudfront.net", ".akamaitechnologies.com", ".akamaiedge.net", ".akadns.net",
        ".1e100.net", ".googleusercontent.com", ".mcast.net", ".root-servers.net", ".cloudapp.azure.com",
        ".fastly.net", ".awsglobalaccelerator.com", ".anchors.atlas.ripe.net",
    ];

    /// <summary>
    /// Whether fetching https://{domain}/favicon.ico directly is worth a try. Reverse-DNS names,
    /// cloud instance hostnames and internal hosts never serve one, and trying cost a TLS failure
    /// or a full timeout each — the slowest part of the chain for exactly the names that have no icon.
    /// </summary>
    public static bool MightServeOwnFavicon(string domain)
    {
        var d = domain.ToLowerInvariant();
        if (!d.Contains('.')) return false;
        if (EmbeddedIpRegex().IsMatch(d)) return false;
        return !NoWebsiteSuffixes.Any(suffix => d.EndsWith(suffix, StringComparison.Ordinal));
    }

    /// <summary>
    /// Writes a fetch result to the persistent cache table — an icon with the configurable TTL
    /// ("retention.iconCache.days", default 30), or an empty row meaning "no icon" for a day.
    /// Uses its own scope because the fetch can outlive the request that started it. Best-effort:
    /// a concurrent insert is not an error, the data is cached either way.
    /// </summary>
    private static async Task UpsertDbCacheAsync(IServiceScopeFactory scopeFactory, string cacheKey, byte[] data, string contentType, bool missing)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();

        DateTime expiresAt;
        if (missing)
        {
            expiresAt = DateTime.UtcNow + MissingCacheDuration;
        }
        else
        {
            var ttlDaysRaw = await db.AppSettings
                .Where(s => s.Key == "retention.iconCache.days")
                .Select(s => s.Value)
                .FirstOrDefaultAsync();
            var ttlDays = int.TryParse(ttlDaysRaw, out var parsed) && parsed > 0 ? parsed : 30;
            expiresAt = DateTime.UtcNow.AddDays(ttlDays);
        }

        var existing = await db.IconCacheEntries.FirstOrDefaultAsync(e => e.CacheKey == cacheKey);
        if (existing != null)
        {
            existing.Data = data;
            existing.ContentType = contentType;
            existing.FetchedAt = DateTime.UtcNow;
            existing.ExpiresAt = expiresAt;
        }
        else
        {
            db.IconCacheEntries.Add(new IconCacheEntry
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
            await db.SaveChangesAsync();
        }
        catch (DbUpdateException)
        {
            // Concurrent insert from another request — already cached, ignore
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
