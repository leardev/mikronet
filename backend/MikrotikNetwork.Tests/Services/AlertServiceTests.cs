using Microsoft.AspNetCore.SignalR;
using Microsoft.Data.Sqlite;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Logging;
using Moq;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

public class AlertServiceTests
{
    private static (AlertService service, AppDbContext db, SqliteConnection connection) CreateService()
    {
        // Use a shared in-memory SQLite connection that stays open
        var connection = new SqliteConnection("DataSource=:memory:");
        connection.Open();

        var options = new DbContextOptionsBuilder<AppDbContext>()
            .UseSqlite(connection)
            .Options;

        // Create and initialize the schema
        var db = new AppDbContext(options);
        db.Database.EnsureCreated();

        // Register DI so that scoped AppDbContext creates NEW instances using the SAME connection
        var serviceCollection = new ServiceCollection();
        serviceCollection.AddScoped(_ =>
        {
            var scopedOptions = new DbContextOptionsBuilder<AppDbContext>()
                .UseSqlite(connection)
                .Options;
            return new AppDbContext(scopedOptions);
        });
        var serviceProvider = serviceCollection.BuildServiceProvider();
        var scopeFactory = serviceProvider.GetRequiredService<IServiceScopeFactory>();

        var httpClientFactory = Mock.Of<IHttpClientFactory>();

        var mockHubContext = new Mock<IHubContext<NetworkHub>>();
        var mockClients = new Mock<IHubClients>();
        var mockClientProxy = new Mock<IClientProxy>();
        mockClients.Setup(c => c.All).Returns(mockClientProxy.Object);
        mockClients.Setup(c => c.Group(It.IsAny<string>())).Returns(mockClientProxy.Object);
        mockHubContext.Setup(h => h.Clients).Returns(mockClients.Object);

        var logger = Mock.Of<ILogger<AlertService>>();

        var service = new AlertService(scopeFactory, httpClientFactory, mockHubContext.Object, logger);
        return (service, db, connection);
    }

    [Fact]
    public void Enqueue_DoesNotThrow()
    {
        var (service, _, connection) = CreateService();
        service.Enqueue(AlertEventType.DeviceOffline, "Router went offline", "device-1");
        connection.Dispose();
    }

    [Fact]
    public async Task ProcessQueue_NoRules_NoNotificationsCreated()
    {
        var (service, _, connection) = CreateService();
        service.Enqueue(AlertEventType.DeviceOffline, "Test alert");

        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        _ = service.StartAsync(cts.Token);
        await Task.Delay(3000);
        await service.StopAsync(CancellationToken.None);

        // Query using a fresh context on the same connection
        var checkOptions = new DbContextOptionsBuilder<AppDbContext>().UseSqlite(connection).Options;
        using var checkDb = new AppDbContext(checkOptions);
        Assert.Empty(checkDb.AlertNotifications);

        connection.Dispose();
    }

    [Fact]
    public async Task ProcessQueue_MatchingRule_CreatesNotification()
    {
        var (service, db, connection) = CreateService();

        db.AlertRules.Add(new AlertRule
        {
            Id = Guid.NewGuid(), Name = "Device Down",
            EventType = AlertEventType.DeviceOffline,
            Channel = AlertChannel.Webhook,
            CooldownMinutes = 0, Enabled = true, CreatedAt = DateTime.UtcNow
        });
        // Add webhook URL so dispatch proceeds (will still fail on mock HttpClient)
        db.AppSettings.Add(new AppSetting { Key = "alert.webhook.url", Value = "http://localhost:9999/hook" });
        await db.SaveChangesAsync();

        service.Enqueue(AlertEventType.DeviceOffline, "Router went offline");

        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        _ = service.StartAsync(cts.Token);
        await Task.Delay(5000);
        await service.StopAsync(CancellationToken.None);

        var checkOptions = new DbContextOptionsBuilder<AppDbContext>().UseSqlite(connection).Options;
        using var checkDb = new AppDbContext(checkOptions);
        var notifications = checkDb.AlertNotifications.ToList();
        Assert.NotEmpty(notifications);
        Assert.Equal("Router went offline", notifications[0].Message);

        connection.Dispose();
    }

    [Fact]
    public async Task ProcessQueue_DisabledRule_NoNotification()
    {
        var (service, db, connection) = CreateService();

        db.AlertRules.Add(new AlertRule
        {
            Id = Guid.NewGuid(), Name = "Disabled Rule",
            EventType = AlertEventType.DeviceOffline,
            Channel = AlertChannel.Email,
            CooldownMinutes = 0, Enabled = false, CreatedAt = DateTime.UtcNow
        });
        await db.SaveChangesAsync();

        service.Enqueue(AlertEventType.DeviceOffline, "Should be ignored");

        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        _ = service.StartAsync(cts.Token);
        await Task.Delay(3000);
        await service.StopAsync(CancellationToken.None);

        var checkOptions = new DbContextOptionsBuilder<AppDbContext>().UseSqlite(connection).Options;
        using var checkDb = new AppDbContext(checkOptions);
        Assert.Empty(checkDb.AlertNotifications);

        connection.Dispose();
    }

    [Fact]
    public async Task ProcessQueue_NonMatchingEventType_NoNotification()
    {
        var (service, db, connection) = CreateService();

        db.AlertRules.Add(new AlertRule
        {
            Id = Guid.NewGuid(), Name = "CPU Only",
            EventType = AlertEventType.HighCpu,
            Channel = AlertChannel.Email,
            CooldownMinutes = 0, Enabled = true, CreatedAt = DateTime.UtcNow
        });
        await db.SaveChangesAsync();

        service.Enqueue(AlertEventType.DeviceOffline, "Wrong event type");

        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        _ = service.StartAsync(cts.Token);
        await Task.Delay(3000);
        await service.StopAsync(CancellationToken.None);

        var checkOptions = new DbContextOptionsBuilder<AppDbContext>().UseSqlite(connection).Options;
        using var checkDb = new AppDbContext(checkOptions);
        Assert.Empty(checkDb.AlertNotifications);

        connection.Dispose();
    }
}
