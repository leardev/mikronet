using Microsoft.AspNetCore.Mvc;
using MikrotikNetwork.Api.Controllers;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Tests.Controllers;

public class SettingsControllerTests
{
    [Fact]
    public async Task GetSettings_SeededDefaults_ReturnsCorrectValues()
    {
        var db = TestDbContextFactory.Create();
        var controller = new SettingsController(db, MockHub.Create());
        var result = await controller.GetSettings();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var settings = Assert.IsType<AppSettingsDto>(okResult.Value);
        Assert.True(settings.DnsEnrichment);
        Assert.Equal(30, settings.RetentionDeviceMetricsDays);
        Assert.Equal(30, settings.RetentionLatencyDays);
        Assert.Equal(14, settings.RetentionTrafficDays); // seeded as 14
        Assert.Equal(30, settings.RetentionGeoTrafficDays);
        Assert.Equal(7, settings.RetentionArpEntriesDays);
        Assert.Equal(30, settings.RetentionClientSessionsDays); // not seeded, defaults to 30
    }

    [Fact]
    public async Task UpdateSettings_OverridesSeededValues()
    {
        var db = TestDbContextFactory.Create();
        var controller = new SettingsController(db, MockHub.Create());

        // Override seeded traffic days (14) to 60
        var result = await controller.UpdateSettings(new AppSettingsUpdateDto(false, 60, null, null, null, null, null, null, null, null));
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var settings = Assert.IsType<AppSettingsDto>(okResult.Value);
        Assert.False(settings.DnsEnrichment);
        Assert.Equal(60, settings.RetentionDeviceMetricsDays);
    }

    [Fact]
    public async Task UpdateSettings_ClampsMinimum()
    {
        var db = TestDbContextFactory.Create();
        var controller = new SettingsController(db, MockHub.Create());
        var dto = new AppSettingsUpdateDto(null, 0, null, null, null, null, null, null, null, null);

        var result = await controller.UpdateSettings(dto);
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var settings = Assert.IsType<AppSettingsDto>(okResult.Value);
        Assert.Equal(1, settings.RetentionDeviceMetricsDays);
    }

    [Fact]
    public async Task UpdateSettings_ClampsMaximum()
    {
        var db = TestDbContextFactory.Create();
        var controller = new SettingsController(db, MockHub.Create());
        var dto = new AppSettingsUpdateDto(null, 99999, null, null, null, null, null, null, null, null);

        var result = await controller.UpdateSettings(dto);
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var settings = Assert.IsType<AppSettingsDto>(okResult.Value);
        Assert.Equal(3650, settings.RetentionDeviceMetricsDays);
    }

    [Fact]
    public async Task UpdateSettings_ToggleDnsEnrichment()
    {
        var db = TestDbContextFactory.Create();
        var controller = new SettingsController(db, MockHub.Create());

        await controller.UpdateSettings(new AppSettingsUpdateDto(false, null, null, null, null, null, null, null, null, null));
        var result = await controller.GetSettings();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var settings = Assert.IsType<AppSettingsDto>(okResult.Value);
        Assert.False(settings.DnsEnrichment);

        await controller.UpdateSettings(new AppSettingsUpdateDto(true, null, null, null, null, null, null, null, null, null));
        result = await controller.GetSettings();
        okResult = Assert.IsType<OkObjectResult>(result.Result);
        settings = Assert.IsType<AppSettingsDto>(okResult.Value);
        Assert.True(settings.DnsEnrichment);
    }

    [Fact]
    public async Task UpdateSettings_UpdateExistingSeededValue()
    {
        var db = TestDbContextFactory.Create();
        // retention.latency.days is seeded as "30", update to 45
        var controller = new SettingsController(db, MockHub.Create());
        var result = await controller.UpdateSettings(new AppSettingsUpdateDto(null, null, 45, null, null, null, null, null, null, null));
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var settings = Assert.IsType<AppSettingsDto>(okResult.Value);
        Assert.Equal(45, settings.RetentionLatencyDays);
    }

    [Fact]
    public async Task PurgeAll_DeletesAllTimeSeries()
    {
        var db = TestDbContextFactory.Create();
        var deviceId = Guid.NewGuid();
        db.Devices.Add(new Device
        {
            Id = deviceId,
            Name = "Test",
            Host = "192.168.1.1",
            Port = 8728,
            Username = "admin",
            EncryptedPassword = "enc",
            DeviceType = DeviceType.RouterOsRouter,
            Status = DeviceStatus.Online
        });
        db.DeviceMetrics.Add(new DeviceMetric { DeviceId = deviceId, Timestamp = DateTime.UtcNow });
        db.TrafficEntries.Add(new TrafficEntry
        {
            DeviceId = deviceId,
            Timestamp = DateTime.UtcNow,
            Application = "HTTPS",
            Protocol = "TCP"
        });
        await db.SaveChangesAsync();

        var controller = new SettingsController(db, MockHub.Create());
        var result = await controller.PurgeAll();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var purge = Assert.IsType<DataPurgeResultDto>(okResult.Value);
        Assert.Equal(1, purge.DeviceMetricsDeleted);
        Assert.Equal(1, purge.TrafficDeleted);
    }

    [Fact]
    public async Task GetSettings_ReturnsLogRetentionDefault()
    {
        var db = TestDbContextFactory.Create();
        var controller = new SettingsController(db, MockHub.Create());
        var result = await controller.GetSettings();
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var settings = Assert.IsType<AppSettingsDto>(okResult.Value);
        Assert.Equal(30, settings.RetentionLogsDays);
    }

    [Fact]
    public async Task UpdateSettings_SetsLogRetention()
    {
        var db = TestDbContextFactory.Create();
        var controller = new SettingsController(db, MockHub.Create());

        var result = await controller.UpdateSettings(new AppSettingsUpdateDto(null, null, null, null, null, null, null, null, 14, null));
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var settings = Assert.IsType<AppSettingsDto>(okResult.Value);
        Assert.Equal(14, settings.RetentionLogsDays);
    }

    [Fact]
    public async Task UpdateSettings_ClampsLogRetentionMinMax()
    {
        var db = TestDbContextFactory.Create();
        var controller = new SettingsController(db, MockHub.Create());

        // Min clamp
        var result = await controller.UpdateSettings(new AppSettingsUpdateDto(null, null, null, null, null, null, null, null, 0, null));
        var okResult = Assert.IsType<OkObjectResult>(result.Result);
        var settings = Assert.IsType<AppSettingsDto>(okResult.Value);
        Assert.Equal(1, settings.RetentionLogsDays);

        // Max clamp
        result = await controller.UpdateSettings(new AppSettingsUpdateDto(null, null, null, null, null, null, null, null, 9999, null));
        okResult = Assert.IsType<OkObjectResult>(result.Result);
        settings = Assert.IsType<AppSettingsDto>(okResult.Value);
        Assert.Equal(3650, settings.RetentionLogsDays);
    }
}
