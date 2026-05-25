using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Logging;
using MikrotikNetwork.Api.Controllers;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;
using Moq;

namespace MikrotikNetwork.Tests.Controllers;

public class CloudflareControllerTests
{
    private static CloudflareController CreateController(AppDbContext db)
    {
        var credentials = new CredentialProtectionService(
            Microsoft.AspNetCore.DataProtection.DataProtectionProvider.Create("test"));
        var httpFactory = new Mock<IHttpClientFactory>();
        httpFactory.Setup(f => f.CreateClient(It.IsAny<string>())).Returns(new HttpClient());
        var scopeFactory = new Mock<IServiceScopeFactory>();
        var logger = new Mock<ILogger<CloudflareDomainIntelService>>();
        var intelService = new CloudflareDomainIntelService(httpFactory.Object, scopeFactory.Object, credentials, logger.Object);
        return new CloudflareController(db, intelService, credentials);
    }

    [Fact]
    public async Task GetConfig_NotConfigured_ReturnsConfiguredFalse()
    {
        var db = TestDbContextFactory.Create();
        var controller = CreateController(db);

        var result = await controller.GetConfig();
        var okResult = Assert.IsType<OkObjectResult>(result);
        var json = System.Text.Json.JsonSerializer.Serialize(okResult.Value);
        Assert.Contains("\"configured\":false", json);
    }

    [Fact]
    public async Task UpsertConfig_CreatesNew()
    {
        var db = TestDbContextFactory.Create();
        var controller = CreateController(db);

        var dto = new CloudflareConfigDto("test-account-123", "test-token-xyz", true);
        var result = await controller.UpsertConfig(dto);
        var okResult = Assert.IsType<OkObjectResult>(result);

        // Verify it's stored in DB
        var config = await db.CloudflareConfigs.FirstOrDefaultAsync();
        Assert.NotNull(config);
        Assert.Equal("test-account-123", config.AccountId);
        Assert.True(config.Enabled);
        // API token should be encrypted (not stored as plain text)
        Assert.NotEqual("test-token-xyz", config.EncryptedApiToken);
        Assert.StartsWith("DPAPI:", config.EncryptedApiToken);
    }

    [Fact]
    public async Task UpsertConfig_UpdatesExisting()
    {
        var db = TestDbContextFactory.Create();
        var controller = CreateController(db);

        // Create initial
        await controller.UpsertConfig(new CloudflareConfigDto("account-1", "token-1", true));

        // Update
        await controller.UpsertConfig(new CloudflareConfigDto("account-2", "token-2", false));

        var configs = await db.CloudflareConfigs.ToListAsync();
        Assert.Single(configs);
        Assert.Equal("account-2", configs[0].AccountId);
    }

    [Fact]
    public async Task UpsertConfig_RequiresAccountId()
    {
        var db = TestDbContextFactory.Create();
        var controller = CreateController(db);

        var result = await controller.UpsertConfig(new CloudflareConfigDto("", "token", null));
        Assert.IsType<BadRequestObjectResult>(result);
    }

    [Fact]
    public async Task UpsertConfig_RequiresApiToken()
    {
        var db = TestDbContextFactory.Create();
        var controller = CreateController(db);

        var result = await controller.UpsertConfig(new CloudflareConfigDto("account", "", null));
        Assert.IsType<BadRequestObjectResult>(result);
    }

    [Fact]
    public async Task DeleteConfig_RemovesConfigAndCache()
    {
        var db = TestDbContextFactory.Create();
        var controller = CreateController(db);

        // Create config
        await controller.UpsertConfig(new CloudflareConfigDto("account", "token", true));

        // Add a cache entry
        db.DomainCategoryCache.Add(new DomainCategoryCache
        {
            Domain = "example.com",
            CategoriesJson = "[]",
            FetchedAt = DateTime.UtcNow,
            ExpiresAt = DateTime.UtcNow.AddDays(7),
        });
        await db.SaveChangesAsync();

        // Delete
        var result = await controller.DeleteConfig();
        Assert.IsType<NoContentResult>(result);

        Assert.Empty(await db.CloudflareConfigs.ToListAsync());
        Assert.Empty(await db.DomainCategoryCache.ToListAsync());
    }

    [Fact]
    public async Task DeleteConfig_NotFound()
    {
        var db = TestDbContextFactory.Create();
        var controller = CreateController(db);

        var result = await controller.DeleteConfig();
        Assert.IsType<NotFoundResult>(result);
    }

    [Fact]
    public async Task GetBulkCategories_RejectsEmpty()
    {
        var db = TestDbContextFactory.Create();
        var controller = CreateController(db);

        var result = await controller.GetBulkCategories(new BulkDomainRequestDto([]));
        Assert.IsType<BadRequestObjectResult>(result);
    }

    [Fact]
    public async Task GetBulkCategories_RejectsMoreThan100()
    {
        var db = TestDbContextFactory.Create();
        var controller = CreateController(db);

        var domains = Enumerable.Range(0, 101).Select(i => $"domain{i}.com").ToList();
        var result = await controller.GetBulkCategories(new BulkDomainRequestDto(domains));
        Assert.IsType<BadRequestObjectResult>(result);
    }

    [Fact]
    public async Task GetCacheStats_ReturnsCorrectCounts()
    {
        var db = TestDbContextFactory.Create();
        var controller = CreateController(db);

        // Add some cached entries
        db.DomainCategoryCache.Add(new DomainCategoryCache
        {
            Domain = "valid.com",
            CategoriesJson = "[{\"id\":1,\"name\":\"Technology\"}]",
            FetchedAt = DateTime.UtcNow,
            ExpiresAt = DateTime.UtcNow.AddDays(7),
        });
        db.DomainCategoryCache.Add(new DomainCategoryCache
        {
            Domain = "expired.com",
            CategoriesJson = "[{\"id\":2,\"name\":\"News\"}]",
            FetchedAt = DateTime.UtcNow.AddDays(-10),
            ExpiresAt = DateTime.UtcNow.AddDays(-3),
        });
        await db.SaveChangesAsync();

        var result = await controller.GetCacheStats();
        var okResult = Assert.IsType<OkObjectResult>(result);
        var json = System.Text.Json.JsonSerializer.Serialize(okResult.Value);
        Assert.Contains("\"total\":2", json);
        Assert.Contains("\"expired\":1", json);
        Assert.Contains("\"valid\":1", json);
    }

    [Fact]
    public async Task ClearCache_DeletesAll()
    {
        var db = TestDbContextFactory.Create();
        var controller = CreateController(db);

        db.DomainCategoryCache.Add(new DomainCategoryCache
        {
            Domain = "a.com",
            CategoriesJson = "[]",
            FetchedAt = DateTime.UtcNow,
            ExpiresAt = DateTime.UtcNow.AddDays(7),
        });
        db.DomainCategoryCache.Add(new DomainCategoryCache
        {
            Domain = "b.com",
            CategoriesJson = "[]",
            FetchedAt = DateTime.UtcNow,
            ExpiresAt = DateTime.UtcNow.AddDays(7),
        });
        await db.SaveChangesAsync();

        var result = await controller.ClearCache();
        var okResult = Assert.IsType<OkObjectResult>(result);

        Assert.Empty(await db.DomainCategoryCache.ToListAsync());
    }

    [Fact]
    public async Task GetConfig_AfterCreate_ReturnsConfiguredTrue()
    {
        var db = TestDbContextFactory.Create();
        var controller = CreateController(db);

        await controller.UpsertConfig(new CloudflareConfigDto("my-account", "my-token", true));

        var result = await controller.GetConfig();
        var okResult = Assert.IsType<OkObjectResult>(result);
        var json = System.Text.Json.JsonSerializer.Serialize(okResult.Value);
        Assert.Contains("\"configured\":true", json);
        Assert.Contains("\"accountId\":\"my-account\"", json);
    }
}
