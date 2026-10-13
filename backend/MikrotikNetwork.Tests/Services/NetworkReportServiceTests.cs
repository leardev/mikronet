using Microsoft.Data.Sqlite;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Logging;
using Moq;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;
using System.Text.Json;

namespace MikrotikNetwork.Tests.Services;

public class NetworkReportServiceTests
{
    private static (NetworkReportService service, AppDbContext db) CreateService()
    {
        var connection = new SqliteConnection("DataSource=:memory:");
        connection.Open();

        var options = new DbContextOptionsBuilder<AppDbContext>().UseSqlite(connection).Options;
        var db = new AppDbContext(options);
        db.Database.EnsureCreated();

        var serviceCollection = new ServiceCollection();
        serviceCollection.AddScoped(_ =>
        {
            var scopedOptions = new DbContextOptionsBuilder<AppDbContext>().UseSqlite(connection).Options;
            return new AppDbContext(scopedOptions);
        });
        var scopeFactory = serviceCollection.BuildServiceProvider().GetRequiredService<IServiceScopeFactory>();

        var service = new NetworkReportService(scopeFactory, Mock.Of<ILogger<NetworkReportService>>());
        return (service, db);
    }

    [Fact]
    public async Task GenerateNowAsync_CreatesNetworkWideAndPerDeviceReports()
    {
        var (service, db) = CreateService();

        var device = new Device { Id = Guid.NewGuid(), Name = "Router1", Host = "10.0.0.1", Username = "admin", EncryptedPassword = "x" };
        db.Devices.Add(device);

        var now = DateTime.UtcNow;
        db.TrafficEntries.AddRange(
            new TrafficEntry { DeviceId = device.Id, Timestamp = now.AddDays(-1), Application = "Netflix", TxBytes = 1000, RxBytes = 50000, SourceMac = "aa:bb:cc:dd:ee:01" },
            new TrafficEntry { DeviceId = device.Id, Timestamp = now.AddDays(-2), Application = "Steam", TxBytes = 500, RxBytes = 20000, SourceMac = "aa:bb:cc:dd:ee:02" }
        );

        db.Clients.Add(new Client { MacAddress = "aa:bb:cc:dd:ee:03", IpAddress = "10.0.0.50", DisplayName = "New Laptop", FirstSeenAt = now.AddDays(-1) });

        await db.SaveChangesAsync();

        var reportId = await service.GenerateNowAsync();

        var reports = await db.NetworkReports.ToListAsync();
        Assert.Equal(2, reports.Count); // one network-wide (DeviceId == null) + one per device
        Assert.Contains(reports, r => r.DeviceId == null && r.Id == reportId);
        Assert.Contains(reports, r => r.DeviceId == device.Id);

        var networkReport = reports.Single(r => r.DeviceId == null);
        var data = JsonSerializer.Deserialize<NetworkReportDataDto>(networkReport.DataJson)!;

        Assert.Equal(1500, data.TotalTxBytes);
        Assert.Equal(70000, data.TotalRxBytes);
        Assert.Equal(2, data.TopApplications.Count);
        Assert.Equal("Netflix", data.TopApplications[0].Application); // higher total bytes
        Assert.Single(data.NewDevices);
        Assert.Equal("New Laptop", data.NewDevices[0].DisplayName);

        var deviceReport = reports.Single(r => r.DeviceId == device.Id);
        var deviceData = JsonSerializer.Deserialize<NetworkReportDataDto>(deviceReport.DataJson)!;
        Assert.Equal(1500, deviceData.TotalTxBytes);
        Assert.Empty(deviceData.NewDevices); // new-device detection is network-wide only
    }

    [Fact]
    public async Task GenerateNowAsync_ComputesWanUptimeFromLatencyMeasurements()
    {
        var (service, db) = CreateService();

        var host = new MonitoredHost { Id = Guid.NewGuid(), Label = "Test Host", Host = "9.9.9.9", Enabled = true };
        db.MonitoredHosts.Add(host);

        var now = DateTime.UtcNow;
        // 8 successful minutes, then 2 minutes where every sample times out (an outage)
        for (var i = 0; i < 8; i++)
            db.LatencyMeasurements.Add(new LatencyMeasurement { MonitoredHostId = host.Id, Timestamp = now.AddMinutes(-i - 3), LatencyMs = 10, IsTimeout = false });
        for (var i = 0; i < 2; i++)
            db.LatencyMeasurements.Add(new LatencyMeasurement { MonitoredHostId = host.Id, Timestamp = now.AddMinutes(-i - 1), LatencyMs = null, IsTimeout = true });

        await db.SaveChangesAsync();

        await service.GenerateNowAsync();

        var report = await db.NetworkReports.Where(r => r.DeviceId == null).SingleAsync();
        var data = JsonSerializer.Deserialize<NetworkReportDataDto>(report.DataJson)!;

        Assert.NotNull(data.UptimePercent);
        Assert.True(data.UptimePercent < 100);
        Assert.Equal(1, data.OutageCount);
    }

    private static NetworkReport ScheduledReport(DateTime start, DateTime end) =>
        new() { Id = Guid.NewGuid(), PeriodStart = start, PeriodEnd = end };

    private static async Task<List<NetworkReport>> NetworkWideReportsAsync(AppDbContext db) =>
        (await db.NetworkReports.AsNoTracking().Where(r => r.DeviceId == null).ToListAsync())
            .OrderBy(r => r.PeriodStart)
            .ToList();

    [Fact]
    public async Task GenerateNowAsync_IsMarkedManual_AndDoesNotShiftTheWeeklySchedule()
    {
        var (service, db) = CreateService();
        var aug16 = new DateTime(2026, 8, 16, 0, 0, 0, DateTimeKind.Utc);
        db.NetworkReports.Add(ScheduledReport(aug16.AddDays(-7), aug16));
        await db.SaveChangesAsync();

        // A manual run mid-afternoon used to become the anchor for every later scheduled period
        await service.GenerateNowAsync();
        await service.GenerateDueReportsAsync(aug16.AddDays(7).AddHours(1));

        var reports = await NetworkWideReportsAsync(db);
        Assert.Single(reports, r => r.IsManual);
        var scheduled = reports.Where(r => !r.IsManual).ToList();
        Assert.Equal(2, scheduled.Count);
        Assert.Equal(aug16, scheduled[1].PeriodStart);
        Assert.Equal(aug16.AddDays(7), scheduled[1].PeriodEnd);
    }

    [Fact]
    public async Task GenerateDueReportsAsync_RealignsADriftedScheduleToMidnight()
    {
        var (service, db) = CreateService();
        // The production chain drifted to 14:15:45 after a manual run that predates the IsManual flag
        var driftedEnd = new DateTime(2026, 10, 11, 14, 15, 45, DateTimeKind.Utc);
        db.NetworkReports.Add(ScheduledReport(driftedEnd.AddDays(-7), driftedEnd));
        await db.SaveChangesAsync();

        await service.GenerateDueReportsAsync(new DateTime(2026, 10, 19, 3, 0, 0, DateTimeKind.Utc));

        var next = (await NetworkWideReportsAsync(db)).Last();
        Assert.Equal(new DateTime(2026, 10, 12, 0, 0, 0, DateTimeKind.Utc), next.PeriodStart);
        Assert.Equal(new DateTime(2026, 10, 19, 0, 0, 0, DateTimeKind.Utc), next.PeriodEnd);
        Assert.Equal(TimeSpan.Zero, next.PeriodEnd.TimeOfDay);
    }

    [Fact]
    public async Task GenerateDueReportsAsync_DoesNothingBeforeThePeriodEnds()
    {
        var (service, db) = CreateService();
        var end = new DateTime(2026, 10, 12, 0, 0, 0, DateTimeKind.Utc);
        db.NetworkReports.Add(ScheduledReport(end.AddDays(-7), end));
        await db.SaveChangesAsync();

        await service.GenerateDueReportsAsync(end.AddDays(6).AddHours(23));

        Assert.Single(await NetworkWideReportsAsync(db));
    }
}
