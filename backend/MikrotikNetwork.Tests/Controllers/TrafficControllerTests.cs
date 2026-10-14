using Microsoft.AspNetCore.Mvc;
using MikrotikNetwork.Api.Controllers;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Controllers;

public class TrafficControllerTests
{
    private TrafficController CreateController(string? dbName = null)
    {
        var db = TestDbContextFactory.Create(dbName);
        return new TrafficController(db, null!, null!, ClientDirectory.For(db));
    }

    [Fact]
    public async Task GetByApplication_Empty_ReturnsEmptySummary()
    {
        var db = TestDbContextFactory.Create();
        var controller = new TrafficController(db, null!, null!, ClientDirectory.For(db));

        var result = await controller.GetByApplication(hours: 24);
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var summary = Assert.IsType<TrafficSummaryDto>(okResult.Value);
        Assert.Equal(0, summary.TotalTxBytes);
        Assert.Equal(0, summary.TotalRxBytes);
        Assert.Empty(summary.Applications);
    }

    [Fact]
    public async Task GetByApplication_GroupsByApp()
    {
        var db = TestDbContextFactory.Create();
        var deviceId = Guid.NewGuid();
        db.Devices.Add(new Device { Id = deviceId, Name = "R1", Host = "10.0.0.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online });
        db.TrafficEntries.AddRange(
            new TrafficEntry { DeviceId = deviceId, Timestamp = DateTime.UtcNow.AddMinutes(-5), Application = "HTTPS", Protocol = "TCP", TxBytes = 1000, RxBytes = 2000 },
            new TrafficEntry { DeviceId = deviceId, Timestamp = DateTime.UtcNow.AddMinutes(-3), Application = "HTTPS", Protocol = "TCP", TxBytes = 500, RxBytes = 1000 },
            new TrafficEntry { DeviceId = deviceId, Timestamp = DateTime.UtcNow.AddMinutes(-2), Application = "DNS", Protocol = "UDP", TxBytes = 100, RxBytes = 200 }
        );
        await db.SaveChangesAsync();

        var controller = new TrafficController(db, null!, null!, ClientDirectory.For(db));
        var result = await controller.GetByApplication(hours: 1);
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var summary = Assert.IsType<TrafficSummaryDto>(okResult.Value);
        Assert.Equal(1600, summary.TotalTxBytes);
        Assert.Equal(3200, summary.TotalRxBytes);
        Assert.Equal(2, summary.Applications.Count);
        Assert.Equal("HTTPS", summary.Applications[0].Application);
    }

    [Fact]
    public async Task GetByApplication_MergesTcpPorts()
    {
        var db = TestDbContextFactory.Create();
        var deviceId = Guid.NewGuid();
        db.Devices.Add(new Device { Id = deviceId, Name = "R1", Host = "10.0.0.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online });
        db.TrafficEntries.AddRange(
            new TrafficEntry { DeviceId = deviceId, Timestamp = DateTime.UtcNow.AddMinutes(-1), Application = "TCP/40800", Protocol = "TCP", TxBytes = 1000, RxBytes = 500 },
            new TrafficEntry { DeviceId = deviceId, Timestamp = DateTime.UtcNow.AddMinutes(-1), Application = "TCP/12345", Protocol = "TCP", TxBytes = 2000, RxBytes = 1000 }
        );
        await db.SaveChangesAsync();

        var controller = new TrafficController(db, null!, null!, ClientDirectory.For(db));
        var result = await controller.GetByApplication(hours: 1);
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var summary = Assert.IsType<TrafficSummaryDto>(okResult.Value);
        Assert.Single(summary.Applications);
        Assert.Equal("TCP", summary.Applications[0].Application);
        Assert.Equal(3000, summary.Applications[0].TxBytes);
        Assert.NotNull(summary.Applications[0].PortBreakdown);
        Assert.Equal(2, summary.Applications[0].PortBreakdown!.Count);
    }

    [Fact]
    public async Task GetByApplication_FiltersByDeviceId()
    {
        var db = TestDbContextFactory.Create();
        var device1 = Guid.NewGuid();
        var device2 = Guid.NewGuid();
        db.Devices.AddRange(
            new Device { Id = device1, Name = "R1", Host = "10.0.0.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online },
            new Device { Id = device2, Name = "R2", Host = "10.0.0.2", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online }
        );
        db.TrafficEntries.AddRange(
            new TrafficEntry { DeviceId = device1, Timestamp = DateTime.UtcNow.AddMinutes(-1), Application = "HTTPS", Protocol = "TCP", TxBytes = 1000, RxBytes = 500 },
            new TrafficEntry { DeviceId = device2, Timestamp = DateTime.UtcNow.AddMinutes(-1), Application = "DNS", Protocol = "UDP", TxBytes = 100, RxBytes = 50 }
        );
        await db.SaveChangesAsync();

        var controller = new TrafficController(db, null!, null!, ClientDirectory.For(db));
        var result = await controller.GetByApplication(hours: 1, deviceId: device1);
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var summary = Assert.IsType<TrafficSummaryDto>(okResult.Value);
        Assert.Single(summary.Applications);
        Assert.Equal("HTTPS", summary.Applications[0].Application);
    }

    [Fact]
    public async Task GetByApplication_ExcludesOldData()
    {
        var db = TestDbContextFactory.Create();
        var deviceId = Guid.NewGuid();
        db.Devices.Add(new Device { Id = deviceId, Name = "R1", Host = "10.0.0.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online });
        db.TrafficEntries.AddRange(
            new TrafficEntry { DeviceId = deviceId, Timestamp = DateTime.UtcNow.AddHours(-25), Application = "HTTPS", Protocol = "TCP", TxBytes = 9000, RxBytes = 9000 },
            new TrafficEntry { DeviceId = deviceId, Timestamp = DateTime.UtcNow.AddMinutes(-1), Application = "DNS", Protocol = "UDP", TxBytes = 100, RxBytes = 50 }
        );
        await db.SaveChangesAsync();

        var controller = new TrafficController(db, null!, null!, ClientDirectory.For(db));
        var result = await controller.GetByApplication(hours: 24);
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var summary = Assert.IsType<TrafficSummaryDto>(okResult.Value);
        Assert.Single(summary.Applications);
        Assert.Equal("DNS", summary.Applications[0].Application);
    }

    [Fact]
    public async Task GetByApplication_TopDestinations_RankedAndLimitedToFivePerApp()
    {
        var db = TestDbContextFactory.Create();
        var deviceId = Guid.NewGuid();
        db.Devices.Add(new Device { Id = deviceId, Name = "R1", Host = "10.0.0.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online });
        // 6 distinct destinations for "HTTPS" (one with a null domain) — only the top 5 by bytes should come back.
        for (var i = 0; i < 6; i++)
        {
            db.TrafficEntries.Add(new TrafficEntry
            {
                DeviceId = deviceId,
                Timestamp = DateTime.UtcNow.AddMinutes(-1),
                Application = "HTTPS",
                Protocol = "TCP",
                DestinationDomain = i == 0 ? null : $"dest{i}.example.com",
                DestinationIp = $"10.0.1.{i}",
                TxBytes = (i + 1) * 100,
                RxBytes = (i + 1) * 100
            });
        }
        await db.SaveChangesAsync();

        var controller = new TrafficController(db, null!, null!, ClientDirectory.For(db));
        var result = await controller.GetByApplication(hours: 1);
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var summary = Assert.IsType<TrafficSummaryDto>(okResult.Value);
        var https = Assert.Single(summary.Applications);
        Assert.NotNull(https.TopDestinations);
        Assert.Equal(5, https.TopDestinations!.Count);
        // Highest-byte destination (i=5, dest5.example.com) must rank first; lowest (i=0, null domain) is dropped.
        Assert.Equal("dest5.example.com", https.TopDestinations[0].Domain);
        Assert.DoesNotContain(https.TopDestinations, d => d.Domain == null);
    }

    [Fact]
    public async Task SearchTraffic_ShortQuery_ReturnsEmpty()
    {
        var db = TestDbContextFactory.Create();
        var controller = new TrafficController(db, null!, null!, ClientDirectory.For(db));
        var result = await controller.SearchTraffic("a", hours: 24);
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var searchResult = Assert.IsType<TrafficSearchResultDto>(okResult.Value);
        Assert.Empty(searchResult.Applications);
    }

    [Fact]
    public async Task SearchTraffic_MatchesByAppName()
    {
        var db = TestDbContextFactory.Create();
        var deviceId = Guid.NewGuid();
        db.Devices.Add(new Device { Id = deviceId, Name = "R1", Host = "10.0.0.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online });
        db.TrafficEntries.AddRange(
            new TrafficEntry { DeviceId = deviceId, Timestamp = DateTime.UtcNow.AddMinutes(-1), Application = "Steam", Protocol = "TCP", TxBytes = 5000, RxBytes = 10000, DestinationDomain = "steamcommunity.com" },
            new TrafficEntry { DeviceId = deviceId, Timestamp = DateTime.UtcNow.AddMinutes(-1), Application = "HTTPS", Protocol = "TCP", TxBytes = 1000, RxBytes = 2000 }
        );
        await db.SaveChangesAsync();

        var controller = new TrafficController(db, null!, null!, ClientDirectory.For(db));
        var result = await controller.SearchTraffic("steam", hours: 1);
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var searchResult = Assert.IsType<TrafficSearchResultDto>(okResult.Value);
        Assert.Single(searchResult.Applications);
        Assert.Equal("Steam", searchResult.Applications[0].Application);
    }
}
