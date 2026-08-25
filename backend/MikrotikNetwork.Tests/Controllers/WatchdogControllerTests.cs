using Microsoft.AspNetCore.Mvc;
using MikrotikNetwork.Api.Controllers;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Tests.Controllers;

public class WatchdogControllerTests
{
    private static WatchdogController CreateController(out Api.Data.AppDbContext db)
    {
        db = TestDbContextFactory.Create();
        return new WatchdogController(db, MockHub.Create());
    }

    [Fact]
    public async Task GetTargets_Empty_ReturnsEmptyList()
    {
        var controller = CreateController(out _);
        var result = await controller.GetTargets();
        var ok = Assert.IsType<OkObjectResult>(result.Result);
        Assert.Empty(Assert.IsAssignableFrom<IReadOnlyList<WatchdogTargetDto>>(ok.Value));
    }

    [Fact]
    public async Task CreateTarget_ValidDto_ReturnsCreated()
    {
        var controller = CreateController(out _);

        var result = await controller.CreateTarget(
            new WatchdogTargetCreateDto("Home", "home.example.com", "dns", 300, 1, null, null));

        var created = Assert.IsType<CreatedAtActionResult>(result.Result);
        var target = Assert.IsType<WatchdogTargetDto>(created.Value);

        Assert.Equal("Home", target.Label);
        Assert.Equal("home.example.com", target.Hostname);
        Assert.Equal("Dns", target.CheckType);
        Assert.Equal(300, target.CheckIntervalSeconds);
        Assert.True(target.Enabled);
    }

    [Fact]
    public async Task CreateTarget_InvalidCheckType_ReturnsBadRequest()
    {
        var controller = CreateController(out _);
        var result = await controller.CreateTarget(
            new WatchdogTargetCreateDto("Bad", "example.com", "Smoke", null, null, null, null));
        Assert.IsType<BadRequestObjectResult>(result.Result);
    }

    [Theory]
    [InlineData("1.1.1.1", "1.1.1.1")]
    [InlineData(" 8.8.8.8:5353 ", "8.8.8.8:5353")]
    [InlineData("2606:4700:4700::1111", "2606:4700:4700::1111")]
    [InlineData("", null)]
    public async Task CreateTarget_NormalizesDnsServer(string input, string? expected)
    {
        var controller = CreateController(out _);

        var result = await controller.CreateTarget(
            new WatchdogTargetCreateDto("Home", "example.com", "Dns", null, null, null, null, input));

        var created = Assert.IsType<CreatedAtActionResult>(result.Result);
        Assert.Equal(expected, Assert.IsType<WatchdogTargetDto>(created.Value).DnsServer);
    }

    [Fact]
    public async Task CreateTarget_InvalidDnsServer_ReturnsBadRequest()
    {
        var controller = CreateController(out _);
        var result = await controller.CreateTarget(
            new WatchdogTargetCreateDto("Home", "example.com", "Dns", null, null, null, null, "not-an-ip"));
        Assert.IsType<BadRequestObjectResult>(result.Result);
    }

    [Fact]
    public async Task UpdateTarget_ChangingDnsServer_ResetsBaseline()
    {
        var controller = CreateController(out var db);
        var target = new WatchdogTarget
        {
            Id = Guid.NewGuid(),
            Label = "Home",
            Hostname = "home.example.com",
            CheckType = WatchdogCheckType.Dns,
            LastValue = "A: 1.2.3.4",
            LastCheckedAt = DateTime.UtcNow
        };
        db.WatchdogTargets.Add(target);
        await db.SaveChangesAsync();

        var result = await controller.UpdateTarget(target.Id,
            new WatchdogTargetUpdateDto(null, null, null, null, null, null, null, null, "9.9.9.9"));

        var dto = Assert.IsType<WatchdogTargetDto>(Assert.IsType<OkObjectResult>(result.Result).Value);
        Assert.Equal("9.9.9.9", dto.DnsServer);
        Assert.Null(dto.LastValue);
        Assert.Null(dto.LastCheckedAt);
    }

    [Fact]
    public async Task CreateTarget_MissingHostname_ReturnsBadRequest()
    {
        var controller = CreateController(out _);
        var result = await controller.CreateTarget(
            new WatchdogTargetCreateDto("Bad", "  ", "Dns", null, null, null, null));
        Assert.IsType<BadRequestObjectResult>(result.Result);
    }

    [Fact]
    public async Task CreateTarget_IntervalBelowMinimum_IsClamped()
    {
        var controller = CreateController(out _);
        var result = await controller.CreateTarget(
            new WatchdogTargetCreateDto("Fast", "example.com", "Ping", 1, null, null, null));

        var created = Assert.IsType<CreatedAtActionResult>(result.Result);
        Assert.Equal(10, Assert.IsType<WatchdogTargetDto>(created.Value).CheckIntervalSeconds);
    }

    [Fact]
    public async Task CreateTarget_DuplicateHostAndType_ReturnsConflict()
    {
        var controller = CreateController(out _);
        await controller.CreateTarget(new WatchdogTargetCreateDto("A", "example.com", "Dns", null, null, null, null));

        var duplicate = await controller.CreateTarget(
            new WatchdogTargetCreateDto("B", "example.com", "Dns", null, null, null, null));

        Assert.IsType<ConflictObjectResult>(duplicate.Result);
    }

    [Fact]
    public async Task CreateTarget_SameHostDifferentType_IsAllowed()
    {
        var controller = CreateController(out _);
        await controller.CreateTarget(new WatchdogTargetCreateDto("A", "example.com", "Dns", null, null, null, null));

        var second = await controller.CreateTarget(
            new WatchdogTargetCreateDto("B", "example.com", "Ping", null, null, null, null));

        Assert.IsType<CreatedAtActionResult>(second.Result);
    }

    [Fact]
    public async Task UpdateTarget_ChangingHostname_ResetsBaseline()
    {
        var controller = CreateController(out var db);
        var target = new WatchdogTarget
        {
            Id = Guid.NewGuid(),
            Label = "Home",
            Hostname = "old.example.com",
            CheckType = WatchdogCheckType.Dns,
            LastValue = "A: 1.2.3.4",
            LastCheckedAt = DateTime.UtcNow
        };
        db.WatchdogTargets.Add(target);
        await db.SaveChangesAsync();

        var result = await controller.UpdateTarget(target.Id,
            new WatchdogTargetUpdateDto(null, "new.example.com", null, null, null, null, null, null));

        var ok = Assert.IsType<OkObjectResult>(result.Result);
        var dto = Assert.IsType<WatchdogTargetDto>(ok.Value);
        Assert.Equal("new.example.com", dto.Hostname);
        Assert.Null(dto.LastValue);
        Assert.Null(dto.LastCheckedAt);
    }

    [Fact]
    public async Task UpdateTarget_Unknown_ReturnsNotFound()
    {
        var controller = CreateController(out _);
        var result = await controller.UpdateTarget(Guid.NewGuid(),
            new WatchdogTargetUpdateDto(null, null, null, null, null, null, null, false));
        Assert.IsType<NotFoundResult>(result.Result);
    }

    [Fact]
    public async Task DeleteTarget_RemovesTarget()
    {
        var controller = CreateController(out var db);
        var created = await controller.CreateTarget(
            new WatchdogTargetCreateDto("Home", "example.com", "Dns", null, null, null, null));
        var id = Assert.IsType<WatchdogTargetDto>(Assert.IsType<CreatedAtActionResult>(created.Result).Value).Id;

        Assert.IsType<NoContentResult>(await controller.DeleteTarget(id));
        Assert.Empty(db.WatchdogTargets);
    }

    [Fact]
    public async Task GetEvents_FiltersByTargetAndTimeRange()
    {
        var controller = CreateController(out var db);
        var targetId = Guid.NewGuid();
        var otherId = Guid.NewGuid();
        db.WatchdogTargets.AddRange(
            new WatchdogTarget { Id = targetId, Label = "A", Hostname = "a.example.com", CheckType = WatchdogCheckType.Dns },
            new WatchdogTarget { Id = otherId, Label = "B", Hostname = "b.example.com", CheckType = WatchdogCheckType.Dns });
        db.WatchdogEvents.AddRange(
            new WatchdogEvent { WatchdogTargetId = targetId, Timestamp = DateTime.UtcNow.AddMinutes(-5), Kind = WatchdogEventKind.DnsChanged, Message = "recent" },
            new WatchdogEvent { WatchdogTargetId = targetId, Timestamp = DateTime.UtcNow.AddDays(-3), Kind = WatchdogEventKind.DnsChanged, Message = "old" },
            new WatchdogEvent { WatchdogTargetId = otherId, Timestamp = DateTime.UtcNow.AddMinutes(-5), Kind = WatchdogEventKind.DnsChanged, Message = "other target" });
        await db.SaveChangesAsync();

        var result = await controller.GetEvents(hours: 24, targetId: targetId);
        var events = Assert.IsAssignableFrom<IReadOnlyList<WatchdogEventDto>>(Assert.IsType<OkObjectResult>(result.Result).Value);

        Assert.Single(events);
        Assert.Equal("recent", events[0].Message);
        Assert.Equal("A", events[0].TargetLabel);
    }

    [Fact]
    public async Task GetOverview_SummarisesTargetsAndChanges()
    {
        var controller = CreateController(out var db);
        var failingId = Guid.NewGuid();
        db.WatchdogTargets.AddRange(
            new WatchdogTarget { Id = failingId, Label = "Down", Hostname = "down.example.com", CheckType = WatchdogCheckType.Ping, LastCheckedAt = DateTime.UtcNow, LastSuccess = false },
            new WatchdogTarget { Id = Guid.NewGuid(), Label = "Up", Hostname = "up.example.com", CheckType = WatchdogCheckType.Ping, LastCheckedAt = DateTime.UtcNow, LastSuccess = true },
            new WatchdogTarget { Id = Guid.NewGuid(), Label = "Paused", Hostname = "paused.example.com", CheckType = WatchdogCheckType.Dns, Enabled = false });
        db.WatchdogEvents.AddRange(
            new WatchdogEvent { WatchdogTargetId = failingId, Timestamp = DateTime.UtcNow, Kind = WatchdogEventKind.Baseline, Message = "baseline" },
            new WatchdogEvent { WatchdogTargetId = failingId, Timestamp = DateTime.UtcNow, Kind = WatchdogEventKind.Unreachable, Message = "down" });
        await db.SaveChangesAsync();

        var result = await controller.GetOverview();
        var overview = Assert.IsType<WatchdogOverviewDto>(Assert.IsType<OkObjectResult>(result.Result).Value);

        Assert.Equal(3, overview.Summary.TotalTargets);
        Assert.Equal(2, overview.Summary.EnabledTargets);
        Assert.Equal(1, overview.Summary.FailingTargets);
        Assert.Equal(1, overview.Summary.ChangesInRange); // Baseline entries are not changes
    }

    [Fact]
    public async Task GetChecks_UnknownTarget_ReturnsNotFound()
    {
        var controller = CreateController(out _);
        var result = await controller.GetChecks(Guid.NewGuid());
        Assert.IsType<NotFoundResult>(result.Result);
    }

    [Fact]
    public async Task GetChecks_ReturnsPointsInRangeOrderedByTime()
    {
        var controller = CreateController(out var db);
        var targetId = Guid.NewGuid();
        db.WatchdogTargets.Add(new WatchdogTarget { Id = targetId, Label = "A", Hostname = "a.example.com", CheckType = WatchdogCheckType.Ping });
        db.WatchdogChecks.AddRange(
            new WatchdogCheck { WatchdogTargetId = targetId, Timestamp = DateTime.UtcNow.AddMinutes(-10), Success = true, LatencyMs = 20 },
            new WatchdogCheck { WatchdogTargetId = targetId, Timestamp = DateTime.UtcNow.AddMinutes(-5), Success = true, LatencyMs = 30 },
            new WatchdogCheck { WatchdogTargetId = targetId, Timestamp = DateTime.UtcNow.AddDays(-2), Success = false, Error = "timeout" });
        await db.SaveChangesAsync();

        var result = await controller.GetChecks(targetId, hours: 1);
        var points = Assert.IsAssignableFrom<IReadOnlyList<WatchdogCheckPointDto>>(Assert.IsType<OkObjectResult>(result.Result).Value);

        Assert.Equal(2, points.Count);
        Assert.Equal(20, points[0].LatencyMs);
        Assert.Equal(30, points[1].LatencyMs);
    }
}
