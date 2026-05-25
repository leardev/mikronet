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
        domain = domain.ToLowerInvariant().Trim().TrimEnd('.');

        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();

        // Check cache first
        var cached = await db.DomainCategoryCache
            .FirstOrDefaultAsync(c => c.Domain == domain, ct);

        if (cached != null && cached.ExpiresAt > DateTime.UtcNow)
        {
            return DeserializeResult(cached);
        }

        // Try Cloudflare API
        var config = await db.CloudflareConfigs.FirstOrDefaultAsync(c => c.Enabled, ct);
        if (config == null) return cached != null ? DeserializeResult(cached) : null;

        var result = await FetchFromCloudflareAsync(config, domain, ct);
        if (result == null) return cached != null ? DeserializeResult(cached) : null;

        // Upsert cache
        if (cached != null)
        {
            cached.CategoriesJson = JsonSerializer.Serialize(result.Categories, JsonOpts);
            cached.PopularityRank = result.PopularityRank;
            cached.RiskScore = result.RiskScore;
            cached.FetchedAt = DateTime.UtcNow;
            cached.ExpiresAt = DateTime.UtcNow.Add(CacheDuration);
        }
        else
        {
            db.DomainCategoryCache.Add(new DomainCategoryCache
            {
                Domain = domain,
                CategoriesJson = JsonSerializer.Serialize(result.Categories, JsonOpts),
                PopularityRank = result.PopularityRank,
                RiskScore = result.RiskScore,
                FetchedAt = DateTime.UtcNow,
                ExpiresAt = DateTime.UtcNow.Add(CacheDuration),
            });
        }

        try
        {
            await db.SaveChangesAsync(ct);
        }
        catch (DbUpdateException)
        {
            // Concurrent insert — ignore, the data is already cached by another request
        }

        return result;
    }

    /// <summary>
    /// Batch lookup: returns categories for multiple domains at once.
    /// Uses cache where available, fetches missing ones from API.
    /// </summary>
    public async Task<Dictionary<string, DomainIntelResult>> GetBulkCategoriesAsync(
        IEnumerable<string> domains, CancellationToken ct = default)
    {
        var results = new Dictionary<string, DomainIntelResult>();
        var normalized = domains
            .Select(d => d.ToLowerInvariant().Trim().TrimEnd('.'))
            .Distinct()
            .ToList();

        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();

        // Batch cache lookup
        var cached = await db.DomainCategoryCache
            .Where(c => normalized.Contains(c.Domain))
            .ToListAsync(ct);

        var now = DateTime.UtcNow;
        var needsFetch = new List<string>();

        foreach (var domain in normalized)
        {
            var entry = cached.FirstOrDefault(c => c.Domain == domain);
            if (entry != null && entry.ExpiresAt > now)
            {
                var r = DeserializeResult(entry);
                if (r != null) results[domain] = r;
            }
            else
            {
                needsFetch.Add(domain);
            }
        }

        // Fetch missing from Cloudflare (with rate limiting — max 20 per call)
        if (needsFetch.Count > 0)
        {
            var config = await db.CloudflareConfigs.FirstOrDefaultAsync(c => c.Enabled, ct);
            if (config != null)
            {
                foreach (var domain in needsFetch.Take(20))
                {
                    var result = await FetchFromCloudflareAsync(config, domain, ct);
                    if (result == null) continue;

                    results[domain] = result;

                    // Upsert cache — re-check DB to handle concurrent inserts
                    var existing = await db.DomainCategoryCache
                        .FirstOrDefaultAsync(c => c.Domain == domain, ct);
                    if (existing != null)
                    {
                        existing.CategoriesJson = JsonSerializer.Serialize(result.Categories, JsonOpts);
                        existing.PopularityRank = result.PopularityRank;
                        existing.RiskScore = result.RiskScore;
                        existing.FetchedAt = now;
                        existing.ExpiresAt = now.Add(CacheDuration);
                    }
                    else
                    {
                        db.DomainCategoryCache.Add(new DomainCategoryCache
                        {
                            Domain = domain,
                            CategoriesJson = JsonSerializer.Serialize(result.Categories, JsonOpts),
                            PopularityRank = result.PopularityRank,
                            RiskScore = result.RiskScore,
                            FetchedAt = now,
                            ExpiresAt = now.Add(CacheDuration),
                        });
                    }

                    // Save per-domain to avoid losing all on a single conflict
                    try
                    {
                        await db.SaveChangesAsync(ct);
                    }
                    catch (DbUpdateException)
                    {
                        // Duplicate key from concurrent request — detach the failed entity and continue
                        foreach (var entry in db.ChangeTracker.Entries()
                            .Where(e => e.State == EntityState.Added))
                        {
                            entry.State = EntityState.Detached;
                        }
                    }
                }
            }
        }

        return results;
    }

    /// <summary>Test the Cloudflare API connection with the given credentials.</summary>
    public async Task<bool> TestConnectionAsync(string accountId, string apiToken, CancellationToken ct = default)
    {
        try
        {
            var client = CreateClient(accountId, apiToken);
            var response = await client.GetAsync($"accounts/{accountId}/intel/domain?domain=cloudflare.com", ct);
            return response.IsSuccessStatusCode;
        }
        catch (Exception ex)
        {
            logger.LogWarning(ex, "Cloudflare API connection test failed");
            return false;
        }
    }

    private async Task<DomainIntelResult?> FetchFromCloudflareAsync(
        CloudflareConfig config, string domain, CancellationToken ct)
    {
        try
        {
            var token = credentials.Unprotect(config.EncryptedApiToken);
            var client = CreateClient(config.AccountId, token);

            var response = await client.GetAsync(
                $"accounts/{config.AccountId}/intel/domain?domain={Uri.EscapeDataString(domain)}", ct);

            if (!response.IsSuccessStatusCode)
            {
                logger.LogDebug("Cloudflare Intel API returned {Status} for {Domain}",
                    response.StatusCode, domain);
                return null;
            }

            var body = await response.Content.ReadAsStringAsync(ct);
            var cfResponse = JsonSerializer.Deserialize<CloudflareIntelResponse>(body, JsonOpts);

            if (cfResponse?.Success != true || cfResponse.Result == null)
                return null;

            var r = cfResponse.Result;
            return new DomainIntelResult
            {
                Domain = domain,
                Categories = (r.ContentCategories ?? [])
                    .Concat(r.InheritedContentCategories ?? [])
                    .DistinctBy(c => c.Id)
                    .ToList(),
                PopularityRank = r.PopularityRank,
                RiskScore = r.RiskScore,
                Application = r.Application?.Name,
            };
        }
        catch (Exception ex)
        {
            logger.LogWarning(ex, "Failed to fetch Cloudflare Intel for {Domain}", domain);
            return null;
        }
    }

    private HttpClient CreateClient(string accountId, string apiToken)
    {
        var client = httpClientFactory.CreateClient("CloudflareIntel");
        client.BaseAddress = new Uri("https://api.cloudflare.com/client/v4/");
        client.Timeout = TimeSpan.FromSeconds(10);
        client.DefaultRequestHeaders.Authorization = new AuthenticationHeaderValue("Bearer", apiToken);
        client.DefaultRequestHeaders.Accept.Add(new MediaTypeWithQualityHeaderValue("application/json"));
        return client;
    }

    private static DomainIntelResult? DeserializeResult(DomainCategoryCache cached)
    {
        var categories = JsonSerializer.Deserialize<List<DomainCategory>>(cached.CategoriesJson, JsonOpts);
        return new DomainIntelResult
        {
            Domain = cached.Domain,
            Categories = categories ?? [],
            PopularityRank = cached.PopularityRank,
            RiskScore = cached.RiskScore,
        };
    }
}

// === Response models for Cloudflare Intel API ===

public class DomainIntelResult
{
    public string Domain { get; set; } = string.Empty;
    public List<DomainCategory> Categories { get; set; } = [];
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
    public int? PopularityRank { get; set; }
    public double? RiskScore { get; set; }
    public CloudflareApplication? Application { get; set; }
}

internal class CloudflareApplication
{
    public int? Id { get; set; }
    public string? Name { get; set; }
}
