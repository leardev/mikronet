using Microsoft.AspNetCore.Mvc;
using MikrotikNetwork.Api.Controllers;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Tests.Controllers;

public class DashboardControllerTests
{
    [Fact]
    public async Task Get_EmptyDatabase_ReturnsZeroed()
    {
        var db = TestDbContextFactory.Create();
        var controller = new DashboardController(db);
        var result = await controller.Get();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var dashboard = Assert.IsType<DashboardDto>(okResult.Value);
        Assert.Equal(0, dashboard.TotalDevices);
        Assert.Equal(0, dashboard.OnlineDevices);
        Assert.Equal(0, dashboard.TotalClients);
        Assert.Equal(0, dashboard.TotalThroughputTx);
        Assert.Equal(0, dashboard.TotalThroughputRx);
        Assert.Equal(0, dashboard.AlertCount);
        Assert.Null(dashboard.WanInfo);
    }

    [Fact]
    public async Task Get_WithDevices_CountsCorrectly()
    {
        var db = TestDbContextFactory.Create();
        db.Devices.AddRange(
            new Device { Id = Guid.NewGuid(), Name = "Router", Host = "10.0.0.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online },
            new Device { Id = Guid.NewGuid(), Name = "Switch", Host = "10.0.0.2", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsSwitch, Status = DeviceStatus.Offline }
        );
        await db.SaveChangesAsync();

        var controller = new DashboardController(db);
        var result = await controller.Get();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var dashboard = Assert.IsType<DashboardDto>(okResult.Value);
        Assert.Equal(2, dashboard.TotalDevices);
        Assert.Equal(1, dashboard.OnlineDevices);
        Assert.Equal(1, dashboard.AlertCount); // Offline device
    }

    [Fact]
    public async Task Get_WithClients_SumsThroughput()
    {
        var db = TestDbContextFactory.Create();
        db.Clients.AddRange(
            new Client { Id = 1, MacAddress = "AA:BB:CC:DD:EE:01", Source = "Mikrotik", Icon = "laptop", TxRate = 1000, RxRate = 2000, FirstSeenAt = DateTime.UtcNow, LastSeenAt = DateTime.UtcNow },
            new Client { Id = 2, MacAddress = "AA:BB:CC:DD:EE:02", Source = "Mikrotik", Icon = "phone", TxRate = 500, RxRate = 800, FirstSeenAt = DateTime.UtcNow, LastSeenAt = DateTime.UtcNow }
        );
        await db.SaveChangesAsync();

        var controller = new DashboardController(db);
        var result = await controller.Get();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var dashboard = Assert.IsType<DashboardDto>(okResult.Value);
        Assert.Equal(2, dashboard.TotalClients);
        Assert.Equal(1500, dashboard.TotalThroughputTx);
        Assert.Equal(2800, dashboard.TotalThroughputRx);
    }

    [Fact]
    public async Task Get_WithWanInfo_IncludesIt()
    {
        var db = TestDbContextFactory.Create();
        var routerId = Guid.NewGuid();
        db.Devices.Add(new Device { Id = routerId, Name = "Router", Host = "10.0.0.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online });
        db.WanInfos.Add(new WanInfo { Id = Guid.NewGuid(), DeviceId = routerId, IpAddress = "1.2.3.4", Gateway = "1.2.3.1", Interface = "ether1" });
        await db.SaveChangesAsync();

        var controller = new DashboardController(db);
        var result = await controller.Get();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var dashboard = Assert.IsType<DashboardDto>(okResult.Value);
        Assert.NotNull(dashboard.WanInfo);
        Assert.Equal("1.2.3.4", dashboard.WanInfo.IpAddress);
        Assert.Equal("ether1", dashboard.WanInfo.Interface);
    }

    [Fact]
    public async Task Get_AlertCount_CountsErrorAndOffline()
    {
        var db = TestDbContextFactory.Create();
        db.Devices.AddRange(
            new Device { Id = Guid.NewGuid(), Name = "R1", Host = "10.0.0.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online },
            new Device { Id = Guid.NewGuid(), Name = "R2", Host = "10.0.0.2", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Error },
            new Device { Id = Guid.NewGuid(), Name = "R3", Host = "10.0.0.3", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Offline },
            new Device { Id = Guid.NewGuid(), Name = "R4", Host = "10.0.0.4", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Pending }
        );
        await db.SaveChangesAsync();

        var controller = new DashboardController(db);
        var result = await controller.Get();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var dashboard = Assert.IsType<DashboardDto>(okResult.Value);
        Assert.Equal(2, dashboard.AlertCount); // Error + Offline
    }

    [Fact]
    public async Task Get_IncludesLatencyData()
    {
        var db = TestDbContextFactory.Create();
        // Use seeded Google host
        var hostId = Guid.Parse("a1000000-0000-0000-0000-000000000001");
        db.LatencyMeasurements.Add(new LatencyMeasurement { MonitoredHostId = hostId, Timestamp = DateTime.UtcNow, LatencyMs = 5.5 });
        await db.SaveChangesAsync();

        var controller = new DashboardController(db);
        var result = await controller.Get();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var dashboard = Assert.IsType<DashboardDto>(okResult.Value);
        Assert.Equal(3, dashboard.Latency.Count); // 3 seeded hosts
        Assert.Equal("Google", dashboard.Latency[0].Label);
        Assert.Equal(5.5, dashboard.Latency[0].LatencyMs);
    }
}
