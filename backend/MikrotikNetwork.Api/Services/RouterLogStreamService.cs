using System.Collections.Concurrent;
using Microsoft.AspNetCore.SignalR;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Background service that opens a dedicated RouterOS API connection to the first
/// RouterOS router and streams /log/listen. Each log entry is broadcast via SignalR
/// and buffered in a ring buffer for the REST API.
/// </summary>
public sealed class RouterLogStreamService(
    IServiceScopeFactory scopeFactory,
    CredentialProtectionService credentials,
    IHubContext<NetworkHub> hub,
    Ids.IdsService ids,
    ModuleSettings modules,
    ILogger<RouterLogStreamService> logger) : BackgroundService
{
    private const int BufferSize = 5000;
    private readonly ConcurrentQueue<RouterLogEntry> _buffer = new();
    private volatile bool _connected;

    public bool IsConnected => _connected;

    /// <summary>Returns the most recent log entries (oldest first, newest at bottom), filtered by retention.</summary>
    public IReadOnlyList<RouterLogEntry> GetRecentLogs()
    {
        var retentionDays = GetRetentionDays();
        var cutoff = DateTime.UtcNow.AddDays(-retentionDays);
        return _buffer.Where(e => e.Timestamp >= cutoff).ToList();
    }

    protected override async Task ExecuteAsync(CancellationToken stoppingToken)
    {
        // Wait for DB to be ready and a router to exist
        await Task.Delay(TimeSpan.FromSeconds(10), stoppingToken);

        while (!stoppingToken.IsCancellationRequested)
        {
            try
            {
                if (!(await modules.GetAsync(stoppingToken)).NeedsRouterLogStream)
                {
                    _buffer.Clear();
                    await Task.Delay(TimeSpan.FromSeconds(15), stoppingToken);
                    continue;
                }
                await StreamLogsAsync(stoppingToken);
            }
            catch (OperationCanceledException) when (stoppingToken.IsCancellationRequested)
            {
                break;
            }
            catch (Exception ex)
            {
                _connected = false;
                logger.LogWarning(ex, "Log stream disconnected, reconnecting in 15s");
                try { await Task.Delay(TimeSpan.FromSeconds(15), stoppingToken); }
                catch (OperationCanceledException) { break; }
            }
        }

        _connected = false;
    }

    private async Task StreamLogsAsync(CancellationToken ct)
    {
        // Find the first RouterOS router
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();

        var device = await db.Devices
            .Where(d => d.DeviceType == DeviceType.RouterOsRouter && d.Status != DeviceStatus.Error)
            .OrderBy(d => d.Name)
            .FirstOrDefaultAsync(ct);

        if (device == null)
        {
            logger.LogDebug("No RouterOS router configured, log stream waiting");
            await Task.Delay(TimeSpan.FromSeconds(30), ct);
            return;
        }

        var password = credentials.Unprotect(device.EncryptedPassword);

        using var client = await RouterOsClient.ConnectAsync(
            device.Host, device.Port, TimeSpan.FromSeconds(30), ct);
        client.ClearSocketTimeouts();
        await client.LoginAsync(device.Username, password, ct);

        _connected = true;
        logger.LogInformation("Log stream connected to {Device}", device.Name);

        await foreach (var entry in client.SubscribeAsync("/log/listen", ct))
        {
            var state = modules.Current;
            if (!state.NeedsRouterLogStream) break;

            var logEntry = new RouterLogEntry
            {
                Timestamp = DateTime.UtcNow,
                Time = entry.GetValueOrDefault("time", ""),
                Topics = entry.GetValueOrDefault("topics", ""),
                Message = entry.GetValueOrDefault("message", ""),
            };

            if (state.Security)
                ids.ObserveRouterLog(logEntry);

            if (!state.Logs)
            {
                _buffer.Clear();
                continue;
            }

            // Buffer with ring-buffer eviction
            _buffer.Enqueue(logEntry);
            while (_buffer.Count > BufferSize)
                _buffer.TryDequeue(out _);

            // Broadcast via SignalR
            await hub.Clients.Group("network").SendAsync("RouterLog", logEntry, ct);
        }

        _connected = false;
    }

    private int GetRetentionDays()
    {
        try
        {
            using var scope = scopeFactory.CreateScope();
            var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
            var setting = db.AppSettings.FirstOrDefault(s => s.Key == "retention.logs.days");
            return setting != null && int.TryParse(setting.Value, out var days) ? days : 30;
        }
        catch
        {
            return 30;
        }
    }
}

/// <summary>A single router log entry received from the /log/listen stream.</summary>
public record RouterLogEntry
{
    public DateTime Timestamp { get; init; }
    public string Time { get; init; } = "";
    public string Topics { get; init; } = "";
    public string Message { get; init; } = "";
}
