using Microsoft.AspNetCore.Mvc;
using MikrotikNetwork.Api.Controllers;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Tests.Controllers;

public class LatencyControllerTests
{
    [Fact]
    public async Task GetHosts_DefaultSeed_Returns3Hosts()
    {
        var db = TestDbContextFactory.Create();
        var controller = new LatencyController(db);
        var result = await controller.GetHosts();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var hosts = Assert.IsAssignableFrom<IReadOnlyList<MonitoredHostDto>>(okResult.Value);
        Assert.Equal(3, hosts.Count); // Seeded: Google, Cloudflare, Facebook
    }

    [Fact]
    public async Task GetHosts_ReturnsOrderedBySortOrder()
    {
        var db = TestDbContextFactory.Create();
        // Seeded hosts are ordered by SortOrder: Google(1), Cloudflare(2), Facebook(3)
        var controller = new LatencyController(db);
        var result = await controller.GetHosts();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var hosts = Assert.IsAssignableFrom<IReadOnlyList<MonitoredHostDto>>(okResult.Value);
        Assert.Equal(3, hosts.Count);
        Assert.Equal("Google", hosts[0].Label);
        Assert.Equal("Cloudflare", hosts[1].Label);
        Assert.Equal("Facebook", hosts[2].Label);
    }

    [Fact]
    public async Task GetHosts_IncludesLatestLatency()
    {
        var db = TestDbContextFactory.Create();
        // Use the seeded Google host
        var hostId = Guid.Parse("a1000000-0000-0000-0000-000000000001");
        db.LatencyMeasurements.AddRange(
            new LatencyMeasurement { MonitoredHostId = hostId, Timestamp = DateTime.UtcNow.AddMinutes(-5), LatencyMs = 10.5 },
            new LatencyMeasurement { MonitoredHostId = hostId, Timestamp = DateTime.UtcNow, LatencyMs = 12.3 }
        );
        await db.SaveChangesAsync();

        var controller = new LatencyController(db);
        var result = await controller.GetHosts();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var hosts = Assert.IsAssignableFrom<IReadOnlyList<MonitoredHostDto>>(okResult.Value);
        Assert.Equal(12.3, hosts[0].LatestLatencyMs);
    }

    [Fact]
    public async Task GetHostDetail_NotFound_Returns404()
    {
        var db = TestDbContextFactory.Create();
        var controller = new LatencyController(db);
        var result = await controller.GetHostDetail(Guid.NewGuid());
        Assert.IsType<NotFoundResult>(result.Result);
    }

    [Fact]
    public async Task GetHostDetail_ReturnsMeasurements()
    {
        var db = TestDbContextFactory.Create();
        var hostId = Guid.Parse("a1000000-0000-0000-0000-000000000001"); // seeded Google
        for (int i = 0; i < 10; i++)
        {
            db.LatencyMeasurements.Add(new LatencyMeasurement
            {
                MonitoredHostId = hostId,
                Timestamp = DateTime.UtcNow.AddMinutes(-i),
                LatencyMs = 10 + i
            });
        }
        await db.SaveChangesAsync();

        var controller = new LatencyController(db);
        var result = await controller.GetHostDetail(hostId, hours: 1);
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var detail = Assert.IsType<LatencyHostDetailDto>(okResult.Value);
        Assert.Equal(10, detail.Measurements.Count);
        Assert.Equal("Google", detail.Host.Label);
    }

    [Fact]
    public async Task GetHostDetail_DownsamplesOver200Points()
    {
        var db = TestDbContextFactory.Create();
        var hostId = Guid.NewGuid();
        db.MonitoredHosts.Add(new MonitoredHost { Id = hostId, Label = "Test", Host = "1.2.3.4", Enabled = true, SortOrder = 1 });
        for (int i = 0; i < 500; i++)
        {
            db.LatencyMeasurements.Add(new LatencyMeasurement
            {

                MonitoredHostId = hostId,
                Timestamp = DateTime.UtcNow.AddSeconds(-i * 10),
                LatencyMs = i % 50
            });
        }
        await db.SaveChangesAsync();

        var controller = new LatencyController(db);
        var result = await controller.GetHostDetail(hostId, hours: 2);
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var detail = Assert.IsType<LatencyHostDetailDto>(okResult.Value);
        Assert.Equal(200, detail.Measurements.Count);
    }

    [Fact]
    public async Task CreateHost_ReturnsCreatedHost()
    {
        var db = TestDbContextFactory.Create();
        var controller = new LatencyController(db);
        var dto = new MonitoredHostCreateDto("Custom", "example.com", 5);
        var result = await controller.CreateHost(dto);
        var createdResult = Assert.IsType<CreatedAtActionResult>(result.Result);
        var host = Assert.IsType<MonitoredHostDto>(createdResult.Value);
        Assert.Equal("Custom", host.Label);
        Assert.Equal("example.com", host.Host);
        Assert.Equal(5, host.SortOrder);
    }

    [Fact]
    public async Task DeleteHost_NotFound_Returns404()
    {
        var db = TestDbContextFactory.Create();
        var controller = new LatencyController(db);
        var result = await controller.DeleteHost(Guid.NewGuid());
        Assert.IsType<NotFoundResult>(result);
    }

    [Fact]
    public async Task DeleteHost_Exists_Returns204()
    {
        var db = TestDbContextFactory.Create();
        var hostId = Guid.NewGuid();
        db.MonitoredHosts.Add(new MonitoredHost { Id = hostId, Label = "Test", Host = "1.2.3.4", Enabled = true, SortOrder = 1 });
        await db.SaveChangesAsync();

        var controller = new LatencyController(db);
        var result = await controller.DeleteHost(hostId);
        Assert.IsType<NoContentResult>(result);
        Assert.Null(await db.MonitoredHosts.FindAsync(hostId));
    }
}
