using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Controllers;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Tests.Controllers;

public class ReportsControllerTests
{
    private static NetworkReport Report(DateTime start, Guid? deviceId = null, bool isManual = false) => new()
    {
        Id = Guid.NewGuid(),
        DeviceId = deviceId,
        PeriodStart = start,
        PeriodEnd = start.AddDays(7),
        IsManual = isManual,
    };

    [Fact]
    public async Task DeleteReport_RemovesTheNetworkReportAndItsPerDeviceReports_Only()
    {
        var db = TestDbContextFactory.Create();
        var device = new Device { Id = Guid.NewGuid(), Name = "gw01", Host = "10.0.0.1", Username = "admin", EncryptedPassword = "x" };
        db.Devices.Add(device);
        // The production duplicate: same week, one anchored at midnight and one at 14:15:45
        var midnight = new DateTime(2026, 8, 16, 0, 0, 0, DateTimeKind.Utc);
        var drifted = new DateTime(2026, 8, 16, 14, 15, 45, DateTimeKind.Utc);
        var duplicate = Report(drifted);
        db.NetworkReports.AddRange(duplicate, Report(drifted, device.Id), Report(midnight), Report(midnight, device.Id));
        await db.SaveChangesAsync();

        var result = await new ReportsController(db, MockHub.Create()).DeleteReport(duplicate.Id);

        Assert.IsType<NoContentResult>(result);
        var left = await db.NetworkReports.AsNoTracking().ToListAsync();
        Assert.Equal(2, left.Count);
        Assert.All(left, r => Assert.Equal(midnight, r.PeriodStart));
        Assert.Single(await db.AuditLogEntries.ToListAsync());
    }

    [Fact]
    public async Task DeleteReport_UnknownId_IsNotFound()
    {
        var db = TestDbContextFactory.Create();
        var result = await new ReportsController(db, MockHub.Create()).DeleteReport(Guid.NewGuid());
        Assert.IsType<NotFoundResult>(result);
    }

    [Fact]
    public async Task GetReports_ExposesTheManualFlag()
    {
        var db = TestDbContextFactory.Create();
        db.NetworkReports.AddRange(Report(new DateTime(2026, 10, 4, 0, 0, 0, DateTimeKind.Utc)), Report(new DateTime(2026, 10, 6, 9, 0, 0, DateTimeKind.Utc), isManual: true));
        await db.SaveChangesAsync();

        var result = await new ReportsController(db, MockHub.Create()).GetReports(deviceId: null);

        var reports = Assert.IsType<List<Api.Dtos.NetworkReportSummaryDto>>(Assert.IsType<OkObjectResult>(result.Result).Value);
        Assert.True(reports[0].IsManual); // newest first
        Assert.False(reports[1].IsManual);
    }
}
