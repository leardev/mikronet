using Microsoft.AspNetCore.Mvc;
using MikrotikNetwork.Api.Controllers;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Tests.Controllers;

public class AuditControllerTests
{
    [Fact]
    public async Task GetAuditLog_Empty_ReturnsEmptyPage()
    {
        var db = TestDbContextFactory.Create();
        var controller = new AuditController(db);
        var result = await controller.GetAuditLog();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var page = Assert.IsType<AuditPageDto>(okResult.Value);
        Assert.Empty(page.Entries);
        Assert.Equal(0, page.Total);
        Assert.Equal(1, page.Page);
        Assert.Equal(50, page.PageSize);
    }

    [Fact]
    public async Task GetAuditLog_WithEntries_ReturnsDescByTimestamp()
    {
        var db = TestDbContextFactory.Create();
        db.AuditLogEntries.AddRange(
            new AuditLogEntry { Username = "admin", Action = "Create", EntityType = "Device", EntityId = "1", Timestamp = DateTime.UtcNow.AddMinutes(-5) },
            new AuditLogEntry { Username = "admin", Action = "Update", EntityType = "Device", EntityId = "1", Timestamp = DateTime.UtcNow.AddMinutes(-2) },
            new AuditLogEntry { Username = "viewer", Action = "Delete", EntityType = "AlertRule", EntityId = "2", Timestamp = DateTime.UtcNow }
        );
        await db.SaveChangesAsync();

        var controller = new AuditController(db);
        var result = await controller.GetAuditLog();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var page = Assert.IsType<AuditPageDto>(okResult.Value);
        Assert.Equal(3, page.Total);
        Assert.Equal(3, page.Entries.Count);
        Assert.Equal("Delete", page.Entries[0].Action); // Most recent first
        Assert.Equal("Create", page.Entries[2].Action);
    }

    [Fact]
    public async Task GetAuditLog_Pagination_Works()
    {
        var db = TestDbContextFactory.Create();
        for (int i = 0; i < 10; i++)
        {
            db.AuditLogEntries.Add(new AuditLogEntry
            {
                Username = "admin", Action = "Update", EntityType = "Device",
                EntityId = $"{i}", Timestamp = DateTime.UtcNow.AddMinutes(-i)
            });
        }
        await db.SaveChangesAsync();

        var controller = new AuditController(db);

        // Page 1, size 3
        var result = await controller.GetAuditLog(1, 3);
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var page = Assert.IsType<AuditPageDto>(okResult.Value);
        Assert.Equal(10, page.Total);
        Assert.Equal(3, page.Entries.Count);
        Assert.Equal(1, page.Page);

        // Page 2, size 3
        result = await controller.GetAuditLog(2, 3);
        okResult = Assert.IsType<OkObjectResult>(result.Result);
        page = Assert.IsType<AuditPageDto>(okResult.Value);
        Assert.Equal(3, page.Entries.Count);
        Assert.Equal(2, page.Page);

        // Page 4, size 3 → only 1 entry
        result = await controller.GetAuditLog(4, 3);
        okResult = Assert.IsType<OkObjectResult>(result.Result);
        page = Assert.IsType<AuditPageDto>(okResult.Value);
        Assert.Single(page.Entries);
    }

    [Fact]
    public async Task GetAuditLog_FilterByAction()
    {
        var db = TestDbContextFactory.Create();
        db.AuditLogEntries.AddRange(
            new AuditLogEntry { Username = "admin", Action = "Create", EntityType = "Device", Timestamp = DateTime.UtcNow },
            new AuditLogEntry { Username = "admin", Action = "Delete", EntityType = "Device", Timestamp = DateTime.UtcNow },
            new AuditLogEntry { Username = "admin", Action = "Create", EntityType = "AlertRule", Timestamp = DateTime.UtcNow }
        );
        await db.SaveChangesAsync();

        var controller = new AuditController(db);
        var result = await controller.GetAuditLog(action: "Create");
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var page = Assert.IsType<AuditPageDto>(okResult.Value);
        Assert.Equal(2, page.Total);
        Assert.All(page.Entries, e => Assert.Equal("Create", e.Action));
    }

    [Fact]
    public async Task GetAuditLog_FilterByEntityType()
    {
        var db = TestDbContextFactory.Create();
        db.AuditLogEntries.AddRange(
            new AuditLogEntry { Username = "admin", Action = "Create", EntityType = "Device", Timestamp = DateTime.UtcNow },
            new AuditLogEntry { Username = "admin", Action = "Delete", EntityType = "AlertRule", Timestamp = DateTime.UtcNow }
        );
        await db.SaveChangesAsync();

        var controller = new AuditController(db);
        var result = await controller.GetAuditLog(entityType: "AlertRule");
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var page = Assert.IsType<AuditPageDto>(okResult.Value);
        Assert.Single(page.Entries);
        Assert.Equal("AlertRule", page.Entries[0].EntityType);
    }

    [Fact]
    public async Task GetAuditLog_PageSizeCappedAt100()
    {
        var db = TestDbContextFactory.Create();
        for (int i = 0; i < 150; i++)
        {
            db.AuditLogEntries.Add(new AuditLogEntry
            {
                Action = "Test", EntityType = "Device", Timestamp = DateTime.UtcNow
            });
        }
        await db.SaveChangesAsync();

        var controller = new AuditController(db);
        var result = await controller.GetAuditLog(1, 500);
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var page = Assert.IsType<AuditPageDto>(okResult.Value);
        Assert.Equal(100, page.Entries.Count); // Capped
        Assert.Equal(150, page.Total);
    }
}
