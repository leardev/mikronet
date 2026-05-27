using System.Net;
using Microsoft.AspNetCore.SignalR;
using Microsoft.Data.Sqlite;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Logging;
using Moq;
using Moq.Protected;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

public class AlertServiceTests
{
    private static (AlertService service, AppDbContext db, SqliteConnection connection) CreateService(bool workingHttp = false)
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

        IHttpClientFactory httpClientFactory;
        if (workingHttp)
        {
            var mockHandler = new Mock<HttpMessageHandler>();
            mockHandler.Protected()
                .Setup<Task<HttpResponseMessage>>("SendAsync",
                    ItExpr.IsAny<HttpRequestMessage>(),
                    ItExpr.IsAny<CancellationToken>())
                .ReturnsAsync(new HttpResponseMessage(HttpStatusCode.OK));
            var httpClient = new HttpClient(mockHandler.Object);
            var mockFactory = new Mock<IHttpClientFactory>();
            mockFactory.Setup(f => f.CreateClient(It.IsAny<string>())).Returns(httpClient);
            httpClientFactory = mockFactory.Object;
        }
        else
        {
            httpClientFactory = Mock.Of<IHttpClientFactory>();
        }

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
        var (service, db, connection) = CreateService(workingHttp: true);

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

    [Fact]
    public async Task ProcessQueue_CooldownPreventsRepeat()
    {
        var (service, db, connection) = CreateService(workingHttp: true);

        db.AlertRules.Add(new AlertRule
        {
            Id = Guid.NewGuid(), Name = "Cooldown Rule",
            EventType = AlertEventType.DeviceOffline,
            Channel = AlertChannel.Webhook,
            CooldownMinutes = 60, // 60 min cooldown
            Enabled = true, CreatedAt = DateTime.UtcNow
        });
        db.AppSettings.Add(new AppSetting { Key = "alert.webhook.url", Value = "http://localhost:9999/hook" });
        await db.SaveChangesAsync();

        // Fire same event twice rapidly
        service.Enqueue(AlertEventType.DeviceOffline, "First alert", "router-1");
        service.Enqueue(AlertEventType.DeviceOffline, "Second alert", "router-1");

        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        _ = service.StartAsync(cts.Token);
        await Task.Delay(5000);
        await service.StopAsync(CancellationToken.None);

        var checkOptions2 = new DbContextOptionsBuilder<AppDbContext>().UseSqlite(connection).Options;
        using var checkDb2 = new AppDbContext(checkOptions2);
        var notifications = checkDb2.AlertNotifications.ToList();
        // Only 1 notification should be created (second one blocked by cooldown)
        Assert.Single(notifications);
        Assert.Equal("First alert", notifications[0].Message);

        connection.Dispose();
    }

    [Fact]
    public async Task ProcessQueue_DifferentTargets_NoCooldownConflict()
    {
        var (service, db, connection) = CreateService(workingHttp: true);

        db.AlertRules.Add(new AlertRule
        {
            Id = Guid.NewGuid(), Name = "Per-Target Rule",
            EventType = AlertEventType.DeviceOffline,
            Channel = AlertChannel.Webhook,
            CooldownMinutes = 60,
            Enabled = true, CreatedAt = DateTime.UtcNow
        });
        db.AppSettings.Add(new AppSetting { Key = "alert.webhook.url", Value = "http://localhost:9999/hook" });
        await db.SaveChangesAsync();

        // Same event type but different targets — both should fire
        service.Enqueue(AlertEventType.DeviceOffline, "Router 1 down", "router-1");
        service.Enqueue(AlertEventType.DeviceOffline, "Router 2 down", "router-2");

        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        _ = service.StartAsync(cts.Token);
        await Task.Delay(5000);
        await service.StopAsync(CancellationToken.None);

        var checkOptions2 = new DbContextOptionsBuilder<AppDbContext>().UseSqlite(connection).Options;
        using var checkDb2 = new AppDbContext(checkOptions2);
        var notifications = checkDb2.AlertNotifications.ToList();
        Assert.Equal(2, notifications.Count);

        connection.Dispose();
    }

    [Fact]
    public async Task ProcessQueue_SuccessfulWebhook_MarkedDelivered()
    {
        var (service, db, connection) = CreateService(workingHttp: true);

        db.AlertRules.Add(new AlertRule
        {
            Id = Guid.NewGuid(), Name = "Webhook Delivered",
            EventType = AlertEventType.HighCpu,
            Channel = AlertChannel.Webhook,
            CooldownMinutes = 0, Enabled = true, CreatedAt = DateTime.UtcNow
        });
        db.AppSettings.Add(new AppSetting { Key = "alert.webhook.url", Value = "http://localhost:9999/hook" });
        await db.SaveChangesAsync();

        service.Enqueue(AlertEventType.HighCpu, "CPU at 95%");

        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        _ = service.StartAsync(cts.Token);
        await Task.Delay(5000);
        await service.StopAsync(CancellationToken.None);

        var checkOptions2 = new DbContextOptionsBuilder<AppDbContext>().UseSqlite(connection).Options;
        using var checkDb2 = new AppDbContext(checkOptions2);
        var notification = checkDb2.AlertNotifications.Single();
        Assert.True(notification.Delivered);
        Assert.Null(notification.Error);

        connection.Dispose();
    }

    [Fact]
    public async Task ProcessQueue_TelegramChannel_Dispatches()
    {
        var (service, db, connection) = CreateService(workingHttp: true);

        db.AlertRules.Add(new AlertRule
        {
            Id = Guid.NewGuid(), Name = "Telegram Alert",
            EventType = AlertEventType.HighMemory,
            Channel = AlertChannel.Telegram,
            CooldownMinutes = 0, Enabled = true, CreatedAt = DateTime.UtcNow
        });
        db.AppSettings.Add(new AppSetting { Key = "alert.telegram.botToken", Value = "123456:ABC-DEF" });
        db.AppSettings.Add(new AppSetting { Key = "alert.telegram.chatId", Value = "-1001234567890" });
        await db.SaveChangesAsync();

        service.Enqueue(AlertEventType.HighMemory, "Memory at 92%");

        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        _ = service.StartAsync(cts.Token);
        await Task.Delay(5000);
        await service.StopAsync(CancellationToken.None);

        var checkOptions2 = new DbContextOptionsBuilder<AppDbContext>().UseSqlite(connection).Options;
        using var checkDb2 = new AppDbContext(checkOptions2);
        var notification = checkDb2.AlertNotifications.Single();
        Assert.True(notification.Delivered);
        Assert.Equal(AlertChannel.Telegram, notification.Channel);

        connection.Dispose();
    }

    [Fact]
    public async Task ProcessQueue_DispatchFailure_RecordsError()
    {
        // Use default (non-working) HttpClient factory — dispatch will throw
        var (service, db, connection) = CreateService();

        db.AlertRules.Add(new AlertRule
        {
            Id = Guid.NewGuid(), Name = "Failing Webhook",
            EventType = AlertEventType.DeviceOffline,
            Channel = AlertChannel.Webhook,
            CooldownMinutes = 0, Enabled = true, CreatedAt = DateTime.UtcNow
        });
        db.AppSettings.Add(new AppSetting { Key = "alert.webhook.url", Value = "http://localhost:9999/hook" });
        await db.SaveChangesAsync();

        service.Enqueue(AlertEventType.DeviceOffline, "Device down");

        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        _ = service.StartAsync(cts.Token);
        await Task.Delay(5000);
        await service.StopAsync(CancellationToken.None);

        var checkOptions2 = new DbContextOptionsBuilder<AppDbContext>().UseSqlite(connection).Options;
        using var checkDb2 = new AppDbContext(checkOptions2);
        var notification = checkDb2.AlertNotifications.Single();
        Assert.False(notification.Delivered);
        Assert.NotNull(notification.Error);

        connection.Dispose();
    }

    [Fact]
    public async Task ProcessQueue_EmailMissingConfig_RecordsError()
    {
        // Email channel but no SMTP settings → should throw and record error
        var (service, db, connection) = CreateService();

        db.AlertRules.Add(new AlertRule
        {
            Id = Guid.NewGuid(), Name = "Email No Config",
            EventType = AlertEventType.HighLatency,
            Channel = AlertChannel.Email,
            CooldownMinutes = 0, Enabled = true, CreatedAt = DateTime.UtcNow
        });
        await db.SaveChangesAsync();

        service.Enqueue(AlertEventType.HighLatency, "Latency spike");

        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        _ = service.StartAsync(cts.Token);
        await Task.Delay(5000);
        await service.StopAsync(CancellationToken.None);

        var checkOptions2 = new DbContextOptionsBuilder<AppDbContext>().UseSqlite(connection).Options;
        using var checkDb2 = new AppDbContext(checkOptions2);
        var notification = checkDb2.AlertNotifications.Single();
        Assert.False(notification.Delivered);
        Assert.Contains("SMTP host not configured", notification.Error!);

        connection.Dispose();
    }

    [Fact]
    public async Task ProcessQueue_TelegramMissingToken_RecordsError()
    {
        var (service, db, connection) = CreateService();

        db.AlertRules.Add(new AlertRule
        {
            Id = Guid.NewGuid(), Name = "Telegram No Token",
            EventType = AlertEventType.HighCpu,
            Channel = AlertChannel.Telegram,
            CooldownMinutes = 0, Enabled = true, CreatedAt = DateTime.UtcNow
        });
        await db.SaveChangesAsync();

        service.Enqueue(AlertEventType.HighCpu, "CPU overload");

        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        _ = service.StartAsync(cts.Token);
        await Task.Delay(5000);
        await service.StopAsync(CancellationToken.None);

        var checkOptions2 = new DbContextOptionsBuilder<AppDbContext>().UseSqlite(connection).Options;
        using var checkDb2 = new AppDbContext(checkOptions2);
        var notification = checkDb2.AlertNotifications.Single();
        Assert.False(notification.Delivered);
        Assert.Contains("Telegram bot token not configured", notification.Error!);

        connection.Dispose();
    }
}
