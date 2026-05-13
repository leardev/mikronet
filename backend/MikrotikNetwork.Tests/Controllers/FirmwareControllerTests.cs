using Microsoft.AspNetCore.Mvc;
using MikrotikNetwork.Api.Controllers;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Tests.Controllers;

public class FirmwareControllerTests
{
    [Fact]
    public async Task GetFirmwareStatus_Empty_ReturnsNullVersions()
    {
        var db = TestDbContextFactory.Create();
        var controller = new FirmwareController(db);
        var result = await controller.GetFirmwareStatus();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var status = Assert.IsType<FirmwareStatusDto>(okResult.Value);
        Assert.Null(status.LatestStable);
        Assert.Null(status.LatestLts);
        Assert.Empty(status.Releases);
        Assert.Empty(status.OutdatedDevices);
    }

    [Fact]
    public async Task GetFirmwareStatus_WithReleases_ReturnsLatestVersions()
    {
        var db = TestDbContextFactory.Create();
        db.FirmwareReleases.AddRange(
            new FirmwareRelease { Channel = "stable", Version = "7.16", CheckedAt = DateTime.UtcNow },
            new FirmwareRelease { Channel = "long-term", Version = "7.15.3", CheckedAt = DateTime.UtcNow.AddHours(-1) },
            new FirmwareRelease { Channel = "stable", Version = "7.15", CheckedAt = DateTime.UtcNow.AddDays(-1) }
        );
        await db.SaveChangesAsync();

        var controller = new FirmwareController(db);
        var result = await controller.GetFirmwareStatus();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var status = Assert.IsType<FirmwareStatusDto>(okResult.Value);
        Assert.Equal("7.16", status.LatestStable);
        Assert.Equal("7.15.3", status.LatestLts);
        Assert.Equal(3, status.Releases.Count);
    }

    [Fact]
    public async Task GetFirmwareStatus_DetectsOutdatedDevices()
    {
        var db = TestDbContextFactory.Create();
        db.FirmwareReleases.AddRange(
            new FirmwareRelease { Channel = "stable", Version = "7.16", CheckedAt = DateTime.UtcNow },
            new FirmwareRelease { Channel = "long-term", Version = "7.15.3", CheckedAt = DateTime.UtcNow }
        );
        db.Devices.AddRange(
            new Device { Id = Guid.NewGuid(), Name = "Outdated Router", Host = "10.0.0.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online, FirmwareVersion = "7.14" },
            new Device { Id = Guid.NewGuid(), Name = "Up-to-date Router", Host = "10.0.0.2", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online, FirmwareVersion = "7.16" },
            new Device { Id = Guid.NewGuid(), Name = "LTS Router", Host = "10.0.0.3", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online, FirmwareVersion = "7.15.3" }
        );
        await db.SaveChangesAsync();

        var controller = new FirmwareController(db);
        var result = await controller.GetFirmwareStatus();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var status = Assert.IsType<FirmwareStatusDto>(okResult.Value);

        // Only the one on 7.14 is outdated — the 7.16 and 7.15.3 match stable/LTS
        Assert.Single(status.OutdatedDevices);
        Assert.Equal("Outdated Router", status.OutdatedDevices[0].Name);
        Assert.Equal("7.14", status.OutdatedDevices[0].CurrentVersion);
    }

    [Fact]
    public async Task GetFirmwareStatus_DevicesWithoutFirmware_NotIncluded()
    {
        var db = TestDbContextFactory.Create();
        db.FirmwareReleases.Add(new FirmwareRelease { Channel = "stable", Version = "7.16", CheckedAt = DateTime.UtcNow });
        db.Devices.Add(new Device
        {
            Id = Guid.NewGuid(), Name = "No FW", Host = "10.0.0.1", Port = 8728,
            Username = "admin", EncryptedPassword = "x",
            DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online,
            FirmwareVersion = null
        });
        await db.SaveChangesAsync();

        var controller = new FirmwareController(db);
        var result = await controller.GetFirmwareStatus();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var status = Assert.IsType<FirmwareStatusDto>(okResult.Value);
        Assert.Empty(status.OutdatedDevices);
    }

    [Fact]
    public async Task GetFirmwareStatus_Releases_OrderedByCheckedAt()
    {
        var db = TestDbContextFactory.Create();
        db.FirmwareReleases.AddRange(
            new FirmwareRelease { Channel = "stable", Version = "7.14", CheckedAt = DateTime.UtcNow.AddDays(-3) },
            new FirmwareRelease { Channel = "stable", Version = "7.16", CheckedAt = DateTime.UtcNow },
            new FirmwareRelease { Channel = "stable", Version = "7.15", CheckedAt = DateTime.UtcNow.AddDays(-1) }
        );
        await db.SaveChangesAsync();

        var controller = new FirmwareController(db);
        var result = await controller.GetFirmwareStatus();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var status = Assert.IsType<FirmwareStatusDto>(okResult.Value);
        Assert.Equal("7.16", status.Releases[0].Version); // Most recent first
        Assert.Equal("7.14", status.Releases[2].Version);
    }
}
