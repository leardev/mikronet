using System.Text;
using Microsoft.AspNetCore.Mvc;
using MikrotikNetwork.Api.Controllers;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Tests.Controllers;

public class ExportControllerTests
{
    [Fact]
    public async Task ExportClientsCsv_Empty_ReturnsHeaderOnly()
    {
        var db = TestDbContextFactory.Create();
        var controller = new ExportController(db);
        var result = await controller.ExportClientsCsv();
        var fileResult = Assert.IsType<FileContentResult>(result);
        Assert.Equal("text/csv", fileResult.ContentType);
        Assert.Equal("clients.csv", fileResult.FileDownloadName);

        var csv = Encoding.UTF8.GetString(fileResult.FileContents);
        var lines = csv.Split('\n', StringSplitOptions.RemoveEmptyEntries);
        Assert.Single(lines); // Header only
        Assert.Contains("MacAddress", lines[0]);
    }

    [Fact]
    public async Task ExportClientsCsv_WithClients_IncludesData()
    {
        var db = TestDbContextFactory.Create();
        db.Clients.Add(new Client
        {
            MacAddress = "AA:BB:CC:DD:EE:01", IpAddress = "192.168.1.10",
            Hostname = "laptop", Source = "Mikrotik", Icon = "laptop",
            FirstSeenAt = DateTime.UtcNow, LastSeenAt = DateTime.UtcNow
        });
        await db.SaveChangesAsync();

        var controller = new ExportController(db);
        var result = await controller.ExportClientsCsv();
        var fileResult = Assert.IsType<FileContentResult>(result);
        var csv = Encoding.UTF8.GetString(fileResult.FileContents);
        var lines = csv.Split('\n', StringSplitOptions.RemoveEmptyEntries);
        Assert.Equal(2, lines.Length); // Header + 1 data row
        Assert.Contains("AA:BB:CC:DD:EE:01", lines[1]);
        Assert.Contains("laptop", lines[1]);
    }

    [Fact]
    public async Task ExportClientsJson_WithClients_ReturnsOkWithArray()
    {
        var db = TestDbContextFactory.Create();
        db.Clients.Add(new Client
        {
            MacAddress = "AA:BB:CC:DD:EE:01", Source = "Mikrotik", Icon = "laptop",
            FirstSeenAt = DateTime.UtcNow, LastSeenAt = DateTime.UtcNow
        });
        await db.SaveChangesAsync();

        var controller = new ExportController(db);
        var result = await controller.ExportClientsJson();
        Assert.IsType<OkObjectResult>(result);
    }

    [Fact]
    public async Task ExportTrafficCsv_RespectsHoursFilter()
    {
        var db = TestDbContextFactory.Create();
        var deviceId = Guid.NewGuid();
        db.Devices.Add(new Device { Id = deviceId, Name = "R1", Host = "10.0.0.1", Port = 8728, Username = "admin", EncryptedPassword = "x", DeviceType = DeviceType.RouterOsRouter, Status = DeviceStatus.Online });
        db.TrafficEntries.AddRange(
            new TrafficEntry { DeviceId = deviceId, Application = "HTTP", Protocol = "TCP", SourceIp = "10.0.0.1", DestinationIp = "1.1.1.1", TxBytes = 100, RxBytes = 200, Timestamp = DateTime.UtcNow },
            new TrafficEntry { DeviceId = deviceId, Application = "DNS", Protocol = "UDP", SourceIp = "10.0.0.1", DestinationIp = "8.8.8.8", TxBytes = 50, RxBytes = 60, Timestamp = DateTime.UtcNow.AddHours(-48) }
        );
        await db.SaveChangesAsync();

        var controller = new ExportController(db);
        var result = await controller.ExportTrafficCsv(24);
        var fileResult = Assert.IsType<FileContentResult>(result);
        var csv = Encoding.UTF8.GetString(fileResult.FileContents);
        var lines = csv.Split('\n', StringSplitOptions.RemoveEmptyEntries);
        Assert.Equal(2, lines.Length); // Header + 1 recent entry (not the 48h old one)
        Assert.Contains("HTTP", lines[1]);
    }

    [Fact]
    public async Task ExportTrafficJson_ReturnsOk()
    {
        var db = TestDbContextFactory.Create();
        var controller = new ExportController(db);
        var result = await controller.ExportTrafficJson(24);
        Assert.IsType<OkObjectResult>(result);
    }

    [Fact]
    public async Task ExportLatencyCsv_WithData_IncludesMeasurements()
    {
        var db = TestDbContextFactory.Create();
        // Seeded host: Google DNS
        var hostId = Guid.Parse("a1000000-0000-0000-0000-000000000001");
        db.LatencyMeasurements.Add(new LatencyMeasurement
        {
            MonitoredHostId = hostId, LatencyMs = 5.5, IsTimeout = false,
            Timestamp = DateTime.UtcNow
        });
        await db.SaveChangesAsync();

        var controller = new ExportController(db);
        var result = await controller.ExportLatencyCsv(24);
        var fileResult = Assert.IsType<FileContentResult>(result);
        var csv = Encoding.UTF8.GetString(fileResult.FileContents);
        Assert.Contains("Google", csv);
        Assert.Contains("5.5", csv);
    }

    [Fact]
    public async Task ExportAuditCsv_WithEntries_ReturnsCsv()
    {
        var db = TestDbContextFactory.Create();
        db.AuditLogEntries.Add(new AuditLogEntry
        {
            Username = "admin", Action = "Create", EntityType = "Device",
            EntityId = "abc", IpAddress = "127.0.0.1",
            Timestamp = DateTime.UtcNow
        });
        await db.SaveChangesAsync();

        var controller = new ExportController(db);
        var result = await controller.ExportAuditCsv(30);
        var fileResult = Assert.IsType<FileContentResult>(result);
        Assert.Equal("audit.csv", fileResult.FileDownloadName);
        var csv = Encoding.UTF8.GetString(fileResult.FileContents);
        Assert.Contains("admin", csv);
        Assert.Contains("Create", csv);
        Assert.Contains("Device", csv);
    }

    [Fact]
    public async Task ExportClientsCsv_EscapesCommasInFields()
    {
        var db = TestDbContextFactory.Create();
        db.Clients.Add(new Client
        {
            MacAddress = "AA:BB:CC:DD:EE:01", Hostname = "device,with,commas",
            Source = "Mikrotik", Icon = "laptop",
            FirstSeenAt = DateTime.UtcNow, LastSeenAt = DateTime.UtcNow
        });
        await db.SaveChangesAsync();

        var controller = new ExportController(db);
        var result = await controller.ExportClientsCsv();
        var fileResult = Assert.IsType<FileContentResult>(result);
        var csv = Encoding.UTF8.GetString(fileResult.FileContents);
        // Commas in hostname should be quoted
        Assert.Contains("\"device,with,commas\"", csv);
    }
}
