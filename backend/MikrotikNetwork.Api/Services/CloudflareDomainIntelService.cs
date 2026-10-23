using System.Net.Http.Headers;
using System.Text.Json;
using System.Text.Json.Serialization;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Queries the Cloudflare Intel API for domain categorization and caches results locally.
/// Endpoint: GET /accounts/{account_id}/intel/domain?domain=X
/// Cloudflare answers with two kinds of category: content categories (what the site is about,
/// e.g. "Search Engines") and risk types (security verdicts such as "Malware" or "Phishing").
/// Both are kept; the IDS dns-category rule depends on the risk types.
/// </summary>
public sealed class CloudflareDomainIntelService(
    IHttpClientFactory httpClientFactory,
    IServiceScopeFactory scopeFactory,
    CredentialProtectionService credentials,
    ILogger<CloudflareDomainIntelService> logger)
{
    private static readonly TimeSpan CacheDuration = TimeSpan.FromDays(7);
    private static readonly JsonSerializerOptions JsonOpts = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower,
        DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull
    };

    /// <summary>
    /// Get domain categories, using cache first, then Cloudflare API.
    /// Returns null if no Cloudflare config or API fails and no cache.
    /// </summary>
    public async Task<DomainIntelResult?> GetDomainCategoryAsync(string domain, CancellationToken ct = default)
    {
        domain = Normalize(domain);
        var results = await GetBulkCategoriesAsync([domain], maxFetch: 1, ct);
        return results.GetValueOrDefault(domain);
    }

    /// <summary>
    /// Batch lookup: returns categories for multiple domains at once.
    /// Uses cache where available and fetches at most <paramref name="maxFetch"/> missing ones from the API;
    /// an expired entry is still returned when it cannot be refreshed.
    /// </summary>
    public async Task<Dictionary<string, DomainIntelResult>> GetBulkCategoriesAsync(
        IEnumerable<string> domains, int maxFetch = 20, CancellationToken ct = default)
    {
        var results = new Dictionary<string, DomainIntelResult>();
        var normalized = domains.Select(Normalize).Where(IsLookupable).Distinct().ToList();
        if (normalized.Count == 0) return results;

        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();

        var cached = await db.DomainCategoryCache
            .Where(c => normalized.Contains(c.Domain))
            .ToDictionaryAsync(c => c.Domain, ct);

        var now = DateTime.UtcNow;
        var needsFetch = new List<string>();
        foreach (var domain in normalized)
        {
            if (cached.TryGetValue(domain, out var entry))
            {
                results[domain] = DeserializeResult(entry);
                if (entry.ExpiresAt > now) continue;
            }
            needsFetch.Add(domain);
        }
        if (needsFetch.Count == 0 || maxFetch <= 0) return results;

        var config = await db.CloudflareConfigs.AsNoTracking().FirstOrDefaultAsync(c => c.Enabled, ct);
        if (config == null) return results;

        foreach (var domain in needsFetch.Take(maxFetch))
        {
            var result = await FetchFromCloudflareAsync(config, domain, ct);
            if (result == null) continue;
            results[domain] = result;
            await UpsertAsync(db, cached.GetValueOrDefault(domain), result, now, ct);
        }
        return results;
    }

    /// <summary>The domains among <paramref name="domains"/> with no cache entry yet (expired ones count as known).</summary>
    public async Task<List<string>> UncachedAsync(IEnumerable<string> domains, CancellationToken ct = default)
    {
        var normalized = domains.Select(Normalize).Where(IsLookupable).Distinct().ToList();
        if (normalized.Count == 0) return [];
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
        var known = await db.DomainCategoryCache.AsNoTracking()
            .Where(c => normalized.Contains(c.Domain))
            .Select(c => c.Domain)
            .ToListAsync(ct);
        return normalized.Except(known).ToList();
    }

    /// <summary>Test the Cloudflare API connection with the given credentials.</summary>
    public async Task<bool> TestConnectionAsync(string accountId, string apiToken, CancellationToken ct = default)
    {
        try
        {
            var client = CreateClient(apiToken);
            var response = await client.GetAsync($"accounts/{accountId}/intel/domain?domain=cloudflare.com", ct);
            return response.IsSuccessStatusCode;
        }
        catch (Exception ex)
        {
            logger.LogWarning(ex, "Cloudflare API connection test failed");
            return false;
        }
    }

    /// <summary>
    /// Names Cloudflare can know about: reverse-lookup zones, single labels and local suffixes
    /// would only spend API quota on a guaranteed empty answer.
    /// </summary>
    public static bool IsLookupable(string domain) =>
        domain.Length is > 3 and <= 253
        && domain.Contains('.')
        && !domain.EndsWith(".arpa", StringComparison.Ordinal)
        && !domain.EndsWith(".local", StringComparison.Ordinal)
        && !domain.EndsWith(".lan", StringComparison.Ordinal)
        && !domain.EndsWith(".home.arpa", StringComparison.Ordinal)
        && !domain.EndsWith(".internal", StringComparison.Ordinal);

    private static string Normalize(string domain) => domain.ToLowerInvariant().Trim().TrimEnd('.');

    private static async Task UpsertAsync(AppDbContext db, DomainCategoryCache? entry, DomainIntelResult result, DateTime now, CancellationToken ct)
    {
        if (entry == null)
        {
            entry = new DomainCategoryCache { Domain = result.Domain };
            db.DomainCategoryCache.Add(entry);
        }
        entry.CategoriesJson = JsonSerializer.Serialize(result.Categories, JsonOpts);
        entry.RiskTypesJson = JsonSerializer.Serialize(result.RiskTypes, JsonOpts);
        entry.Application = result.Application is { Length: > 100 } app ? app[..100] : result.Application;
        entry.PopularityRank = result.PopularityRank;
        entry.RiskScore = result.RiskScore;
        entry.FetchedAt = now;
        entry.ExpiresAt = now.Add(CacheDuration);

        // Saved per domain so one conflict does not lose the rest
        try
        {
            await db.SaveChangesAsync(ct);
        }
        catch (DbUpdateException)
        {
            // Another request cached the same domain first; its row is just as good
            db.Entry(entry).State = EntityState.Detached;
        }
    }

    private async Task<DomainIntelResult?> FetchFromCloudflareAsync(
        CloudflareConfig config, string domain, CancellationToken ct)
    {
        try
        {
            var token = credentials.Unprotect(config.EncryptedApiToken);
            var client = CreateClient(token);

            var response = await client.GetAsync(
                $"accounts/{config.AccountId}/intel/domain?domain={Uri.EscapeDataString(domain)}", ct);

            if (!response.IsSuccessStatusCode)
            {
                logger.LogDebug("Cloudflare Intel API returned {Status} for {Domain}",
                    response.StatusCode, domain);
                return null;
            }

            var body = await response.Content.ReadAsStringAsync(ct);
            logger.LogTrace("Cloudflare Intel {Domain}: {Body}", domain, body);
            return Parse(domain, body);
        }
        catch (Exception ex) when (ex is not OperationCanceledException || !ct.IsCancellationRequested)
        {
            logger.LogWarning(ex, "Failed to fetch Cloudflare Intel for {Domain}", domain);
            return null;
        }
    }

    /// <summary>
    /// Reads one /intel/domain response; null unless Cloudflare reports success. A subdomain
    /// inherits its parent's categories and risk types, so the inherited lists are merged in.
    /// </summary>
    public static DomainIntelResult? Parse(string domain, string json)
    {
        var response = JsonSerializer.Deserialize<CloudflareIntelResponse>(json, JsonOpts);
        return response is { Success: true, Result: { } r } ? ToResult(domain, r) : null;
    }

    private static DomainIntelResult ToResult(string domain, CloudflareIntelResult r) => new()
    {
        Domain = domain,
        Categories = (r.ContentCategories ?? [])
            .Concat(r.InheritedContentCategories ?? [])
            .DistinctBy(c => c.Id)
            .ToList(),
        RiskTypes = SpecificFirst((r.RiskType ?? [])
            .Concat(r.RiskTypes ?? [])
            .Concat(r.InheritedRiskTypes ?? [])
            .DistinctBy(c => c.Id)),
        PopularityRank = r.PopularityRank,
        RiskScore = r.RiskScore,
        Application = r.Application?.Name,
    };

    /// <summary>
    /// Cloudflare lists the parent group next to the verdict ("Security threats" beside "Malware"):
    /// keep only the specific entries when there are any, so the first one names the threat.
    /// </summary>
    private static List<DomainCategory> SpecificFirst(IEnumerable<DomainCategory> categories)
    {
        var all = categories.ToList();
        var specific = all.Where(c => c.SuperCategoryId != null).ToList();
        return specific.Count > 0 ? specific : all;
    }

    private HttpClient CreateClient(string apiToken)
    {
        var client = httpClientFactory.CreateClient("CloudflareIntel");
        client.BaseAddress = new Uri("https://api.cloudflare.com/client/v4/");
        client.Timeout = TimeSpan.FromSeconds(10);
        client.DefaultRequestHeaders.Authorization = new AuthenticationHeaderValue("Bearer", apiToken);
        client.DefaultRequestHeaders.Accept.Add(new MediaTypeWithQualityHeaderValue("application/json"));
        return client;
    }

    private static DomainIntelResult DeserializeResult(DomainCategoryCache cached) => new()
    {
        Domain = cached.Domain,
        Categories = ParseCategories(cached.CategoriesJson),
        RiskTypes = ParseCategories(cached.RiskTypesJson),
        PopularityRank = cached.PopularityRank,
        RiskScore = cached.RiskScore,
        Application = cached.Application,
    };

    private static List<DomainCategory> ParseCategories(string? json)
    {
        if (string.IsNullOrWhiteSpace(json)) return [];
        try { return JsonSerializer.Deserialize<List<DomainCategory>>(json, JsonOpts) ?? []; }
        catch (JsonException) { return []; }
    }
}

// === Response models for Cloudflare Intel API ===

public class DomainIntelResult
{
    public string Domain { get; set; } = string.Empty;
    /// <summary>Content categories: what the site is about.</summary>
    public List<DomainCategory> Categories { get; set; } = [];
    /// <summary>Security categories (Cloudflare "risk types"): Malware, Phishing, Command and Control…</summary>
    public List<DomainCategory> RiskTypes { get; set; } = [];
    public int? PopularityRank { get; set; }
    public double? RiskScore { get; set; }
    public string? Application { get; set; }
}

public class DomainCategory
{
    public int Id { get; set; }
    public string Name { get; set; } = string.Empty;
    public int? SuperCategoryId { get; set; }
}

// Internal Cloudflare API response models
internal class CloudflareIntelResponse
{
    public bool Success { get; set; }
    public CloudflareIntelResult? Result { get; set; }
}

internal class CloudflareIntelResult
{
    public List<DomainCategory>? ContentCategories { get; set; }
    public List<DomainCategory>? InheritedContentCategories { get; set; }
    /// <summary>The live API sends "risk_type" (singular); the documented plural is read too.</summary>
    [JsonPropertyName("risk_type")]
    public List<DomainCategory>? RiskType { get; set; }
    public List<DomainCategory>? RiskTypes { get; set; }
    public List<DomainCategory>? InheritedRiskTypes { get; set; }
    public int? PopularityRank { get; set; }
    public double? RiskScore { get; set; }
    public CloudflareApplication? Application { get; set; }
}

internal class CloudflareApplication
{
    public int? Id { get; set; }
    public string? Name { get; set; }
}
