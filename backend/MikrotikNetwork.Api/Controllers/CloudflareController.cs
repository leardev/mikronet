using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/cloudflare")]
public class CloudflareController(
    AppDbContext db,
    CloudflareDomainIntelService intelService,
    CredentialProtectionService credentials) : ControllerBase
{
    // === Config CRUD ===

    [HttpGet("config")]
    public async Task<IActionResult> GetConfig()
    {
        var config = await db.CloudflareConfigs.FirstOrDefaultAsync();
        if (config == null) return Ok(new { configured = false });

        return Ok(new
        {
            configured = true,
            accountId = config.AccountId,
            enabled = config.Enabled,
            createdAt = config.CreatedAt,
        });
    }

    [HttpPut("config")]
    public async Task<IActionResult> UpsertConfig([FromBody] CloudflareConfigDto dto)
    {
        if (string.IsNullOrWhiteSpace(dto.AccountId) || string.IsNullOrWhiteSpace(dto.ApiToken))
            return BadRequest(new { error = "AccountId and ApiToken are required" });

        var config = await db.CloudflareConfigs.FirstOrDefaultAsync();

        if (config == null)
        {
            config = new CloudflareConfig
            {
                Id = Guid.NewGuid(),
                AccountId = dto.AccountId.Trim(),
                EncryptedApiToken = credentials.Protect(dto.ApiToken.Trim()),
                Enabled = dto.Enabled ?? true,
                CreatedAt = DateTime.UtcNow,
            };
            db.CloudflareConfigs.Add(config);
        }
        else
        {
            config.AccountId = dto.AccountId.Trim();
            config.EncryptedApiToken = credentials.Protect(dto.ApiToken.Trim());
            if (dto.Enabled.HasValue) config.Enabled = dto.Enabled.Value;
        }

        await db.SaveChangesAsync();
        return Ok(new { configured = true, accountId = config.AccountId, enabled = config.Enabled });
    }

    [HttpDelete("config")]
    public async Task<IActionResult> DeleteConfig()
    {
        var config = await db.CloudflareConfigs.FirstOrDefaultAsync();
        if (config == null) return NotFound();

        db.CloudflareConfigs.Remove(config);

        // Also clear the category cache
        await db.DomainCategoryCache.ExecuteDeleteAsync();
        await db.SaveChangesAsync();
        return NoContent();
    }

    [HttpPost("config/test")]
    public async Task<IActionResult> TestConnection([FromBody] CloudflareConfigDto dto)
    {
        if (string.IsNullOrWhiteSpace(dto.AccountId) || string.IsNullOrWhiteSpace(dto.ApiToken))
            return BadRequest(new { error = "AccountId and ApiToken are required" });

        var success = await intelService.TestConnectionAsync(dto.AccountId.Trim(), dto.ApiToken.Trim());
        return Ok(new { success });
    }

    // === Domain Category Lookup ===

    [HttpGet("domain")]
    public async Task<IActionResult> GetDomainCategory([FromQuery] string domain)
    {
        if (string.IsNullOrWhiteSpace(domain))
            return BadRequest(new { error = "domain query parameter is required" });

        var result = await intelService.GetDomainCategoryAsync(domain.Trim());
        if (result == null) return Ok(new { domain = domain.Trim(), categories = Array.Empty<object>() });

        return Ok(result);
    }

    [HttpPost("domains")]
    public async Task<IActionResult> GetBulkCategories([FromBody] BulkDomainRequestDto dto)
    {
        if (dto.Domains == null || dto.Domains.Count == 0)
            return BadRequest(new { error = "domains array is required" });

        if (dto.Domains.Count > 100)
            return BadRequest(new { error = "Maximum 100 domains per request" });

        var results = await intelService.GetBulkCategoriesAsync(dto.Domains);
        return Ok(results);
    }

    // === Cache Management ===

    [HttpDelete("cache")]
    public async Task<IActionResult> ClearCache()
    {
        var deleted = await db.DomainCategoryCache.ExecuteDeleteAsync();
        return Ok(new { deleted });
    }

    [HttpGet("cache/stats")]
    public async Task<IActionResult> GetCacheStats()
    {
        var total = await db.DomainCategoryCache.CountAsync();
        var expired = await db.DomainCategoryCache.CountAsync(c => c.ExpiresAt < DateTime.UtcNow);
        return Ok(new { total, expired, valid = total - expired });
    }
}

public record CloudflareConfigDto(string AccountId, string ApiToken, bool? Enabled);
public record BulkDomainRequestDto(List<string> Domains);
