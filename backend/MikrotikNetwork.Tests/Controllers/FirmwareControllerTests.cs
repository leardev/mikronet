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
    public async Task GetFirmwareStatus_PicksNewestVersionNotNewestRow()
    {
        // The RSS feed is not ordered by version, so insert order must not decide the winner.
        var db = TestDbContextFactory.Create();
        db.FirmwareReleases.AddRange(
            new FirmwareRelease { Channel = "stable", Version = "7.24.1", CheckedAt = DateTime.UtcNow.AddDays(-2) },
            new FirmwareRelease { Channel = "stable", Version = "7.23.3", CheckedAt = DateTime.UtcNow },
            new FirmwareRelease { Channel = "long-term", Version = "7.21.5", CheckedAt = DateTime.UtcNow }
        );
        await db.SaveChangesAsync();

        var controller = new FirmwareController(db);
        var result = await controller.GetFirmwareStatus();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var status = Assert.IsType<FirmwareStatusDto>(okResult.Value);
        Assert.Equal("7.24.1", status.LatestStable);
        Assert.Equal("7.21.5", status.LatestLts);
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

    [Fact]
    public async Task GetFirmwareStatus_RcVersions_NotFlaggedAsOutdated()
    {
        var db = TestDbContextFactory.Create();
        db.FirmwareReleases.AddRange(
            new FirmwareRelease { Channel = "stable", Version = "7.22.3", CheckedAt = DateTime.UtcNow },
            new FirmwareRelease { Channel = "long-term", Version = "7.21.4", CheckedAt = DateTime.UtcNow }
        );
        db.Devices.AddRange(
            new Device { Id = Guid.NewGuid(), Name = "RC Router", Host = "10.0.0.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online, FirmwareVersion = "7.23rc2" },
            new Device { Id = Guid.NewGuid(), Name = "Beta Router", Host = "10.0.0.2", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online, FirmwareVersion = "7.23beta1" },
            new Device { Id = Guid.NewGuid(), Name = "Outdated Router", Host = "10.0.0.3", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online, FirmwareVersion = "7.20" }
        );
        await db.SaveChangesAsync();

        var controller = new FirmwareController(db);
        var result = await controller.GetFirmwareStatus();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var status = Assert.IsType<FirmwareStatusDto>(okResult.Value);

        // Only 7.20 is outdated — RC and beta versions should NOT be flagged
        Assert.Single(status.OutdatedDevices);
        Assert.Equal("Outdated Router", status.OutdatedDevices[0].Name);
    }

    [Fact]
    public async Task GetFirmwareStatus_OutdatedDevices_OrderedByTypeAndName()
    {
        var db = TestDbContextFactory.Create();
        db.FirmwareReleases.Add(new FirmwareRelease { Channel = "stable", Version = "7.22.3", CheckedAt = DateTime.UtcNow });
        db.Devices.AddRange(
            new Device { Id = Guid.NewGuid(), Name = "ZSwitch", Host = "10.0.0.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsSwitch, Status = DeviceStatus.Online, FirmwareVersion = "7.20" },
            new Device { Id = Guid.NewGuid(), Name = "ARouter", Host = "10.0.0.2", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online, FirmwareVersion = "7.20" },
            new Device { Id = Guid.NewGuid(), Name = "BRouter", Host = "10.0.0.3", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online, FirmwareVersion = "7.20" }
        );
        await db.SaveChangesAsync();

        var controller = new FirmwareController(db);
        var result = await controller.GetFirmwareStatus();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var status = Assert.IsType<FirmwareStatusDto>(okResult.Value);

        Assert.Equal(3, status.OutdatedDevices.Count);
        // Routers first (alphabetically), then switches
        Assert.Equal("ARouter", status.OutdatedDevices[0].Name);
        Assert.Equal("BRouter", status.OutdatedDevices[1].Name);
        Assert.Equal("ZSwitch", status.OutdatedDevices[2].Name);
    }
}
