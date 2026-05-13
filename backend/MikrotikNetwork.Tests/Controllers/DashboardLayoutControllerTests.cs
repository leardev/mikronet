using System.Security.Claims;
using Microsoft.AspNetCore.Http;
using Microsoft.AspNetCore.Mvc;
using MikrotikNetwork.Api.Controllers;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Tests.Controllers;

public class DashboardLayoutControllerTests
{
    private static DashboardLayoutController CreateController(AppDbContext db, string username = "testuser")
    {
        var controller = new DashboardLayoutController(db);
        controller.ControllerContext = new ControllerContext
        {
            HttpContext = new DefaultHttpContext
            {
                User = new ClaimsPrincipal(new ClaimsIdentity(
                    [new Claim(ClaimTypes.Name, username)], "test"))
            }
        };
        return controller;
    }

    [Fact]
    public async Task GetLayout_NoSaved_ReturnsDefault()
    {
        var db = TestDbContextFactory.Create();
        var controller = CreateController(db);
        var result = await controller.GetLayout();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var layout = Assert.IsType<DashboardLayoutDto>(okResult.Value);
        Assert.Contains("stats", layout.LayoutJson);
        Assert.Contains("devices", layout.LayoutJson);
    }

    [Fact]
    public async Task SaveLayout_CreatesNew()
    {
        var db = TestDbContextFactory.Create();
        var controller = CreateController(db);

        var json = """[{"id":"stats","type":"stats","x":0,"y":0}]""";
        var result = await controller.SaveLayout(new DashboardLayoutSaveDto(json));
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var layout = Assert.IsType<DashboardLayoutDto>(okResult.Value);
        Assert.Equal(json, layout.LayoutJson);
    }

    [Fact]
    public async Task SaveLayout_UpdatesExisting()
    {
        var db = TestDbContextFactory.Create();
        var controller = CreateController(db);

        var json1 = """[{"id":"a"}]""";
        var json2 = """[{"id":"b"}]""";
        await controller.SaveLayout(new DashboardLayoutSaveDto(json1));
        var result = await controller.SaveLayout(new DashboardLayoutSaveDto(json2));
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var layout = Assert.IsType<DashboardLayoutDto>(okResult.Value);
        Assert.Equal(json2, layout.LayoutJson);

        // DB should have exactly one entry for this user
        Assert.Single(db.DashboardLayouts.Where(l => l.Username == "testuser"));
    }

    [Fact]
    public async Task GetLayout_RetrievesSavedLayout()
    {
        var db = TestDbContextFactory.Create();
        var controller = CreateController(db);

        var json = """[{"id":"custom"}]""";
        await controller.SaveLayout(new DashboardLayoutSaveDto(json));
        var result = await controller.GetLayout();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var layout = Assert.IsType<DashboardLayoutDto>(okResult.Value);
        Assert.Equal(json, layout.LayoutJson);
    }

    [Fact]
    public async Task ResetLayout_RemovesSavedLayout()
    {
        var db = TestDbContextFactory.Create();
        var controller = CreateController(db);

        await controller.SaveLayout(new DashboardLayoutSaveDto("""[{"id":"x"}]"""));
        var deleteResult = await controller.ResetLayout();
        Assert.IsType<NoContentResult>(deleteResult);

        // Should return default after reset
        var result = await controller.GetLayout();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var layout = Assert.IsType<DashboardLayoutDto>(okResult.Value);
        Assert.Contains("stats", layout.LayoutJson); // Default layout
    }

    [Fact]
    public async Task ResetLayout_NoSaved_NoError()
    {
        var db = TestDbContextFactory.Create();
        var controller = CreateController(db);

        var result = await controller.ResetLayout();
        Assert.IsType<NoContentResult>(result);
    }

    [Fact]
    public async Task PerUserIsolation_DifferentUsersGetDifferentLayouts()
    {
        var db = TestDbContextFactory.Create();
        var controller1 = CreateController(db, "alice");
        var controller2 = CreateController(db, "bob");

        await controller1.SaveLayout(new DashboardLayoutSaveDto("""[{"id":"alice-layout"}]"""));
        await controller2.SaveLayout(new DashboardLayoutSaveDto("""[{"id":"bob-layout"}]"""));

        var result1 = await controller1.GetLayout();
        var ok1 = Assert.IsType<OkObjectResult>(result1.Result);
        var layout1 = Assert.IsType<DashboardLayoutDto>(ok1.Value);
        Assert.Contains("alice-layout", layout1.LayoutJson);

        var result2 = await controller2.GetLayout();
        var ok2 = Assert.IsType<OkObjectResult>(result2.Result);
        var layout2 = Assert.IsType<DashboardLayoutDto>(ok2.Value);
        Assert.Contains("bob-layout", layout2.LayoutJson);
    }

    [Fact]
    public async Task GetLayout_DefaultLayoutFallback()
    {
        var db = TestDbContextFactory.Create();
        // Add a "default" layout
        db.DashboardLayouts.Add(new DashboardLayout
        {
            Username = "default",
            LayoutJson = """[{"id":"org-default"}]""",
            UpdatedAt = DateTime.UtcNow
        });
        await db.SaveChangesAsync();

        var controller = CreateController(db, "newuser");
        var result = await controller.GetLayout();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var layout = Assert.IsType<DashboardLayoutDto>(okResult.Value);
        Assert.Contains("org-default", layout.LayoutJson);
    }
}
