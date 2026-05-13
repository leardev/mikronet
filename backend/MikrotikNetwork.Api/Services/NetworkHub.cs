using Microsoft.AspNetCore.SignalR;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// SignalR hub for real-time network updates.
/// Clients subscribe to receive push notifications for device status changes,
/// new clients, latency alerts, and metric updates.
/// </summary>
public class NetworkHub : Hub
{
    public override async Task OnConnectedAsync()
    {
        await Groups.AddToGroupAsync(Context.ConnectionId, "network");
        await base.OnConnectedAsync();
    }
}

/// <summary>
/// Extension methods to broadcast events from backend services.
/// </summary>
public static class NetworkHubExtensions
{
    public static Task DeviceStatusChanged(this IHubContext<NetworkHub> hub, Guid deviceId, string name, string status)
        => hub.Clients.Group("network").SendAsync("DeviceStatusChanged", new { deviceId, name, status, timestamp = DateTime.UtcNow });

    public static Task ClientConnected(this IHubContext<NetworkHub> hub, string macAddress, string? hostname, string? ipAddress)
        => hub.Clients.Group("network").SendAsync("ClientConnected", new { macAddress, hostname, ipAddress, timestamp = DateTime.UtcNow });

    public static Task ClientDisconnected(this IHubContext<NetworkHub> hub, string macAddress, string? hostname)
        => hub.Clients.Group("network").SendAsync("ClientDisconnected", new { macAddress, hostname, timestamp = DateTime.UtcNow });

    public static Task MetricsUpdated(this IHubContext<NetworkHub> hub)
        => hub.Clients.Group("network").SendAsync("MetricsUpdated", new { timestamp = DateTime.UtcNow });

    public static Task LatencyAlert(this IHubContext<NetworkHub> hub, string host, double? latencyMs, bool isTimeout)
        => hub.Clients.Group("network").SendAsync("LatencyAlert", new { host, latencyMs, isTimeout, timestamp = DateTime.UtcNow });

    public static Task AlertTriggered(this IHubContext<NetworkHub> hub, string eventType, string message)
        => hub.Clients.Group("network").SendAsync("AlertTriggered", new { eventType, message, timestamp = DateTime.UtcNow });

    public static Task FirmwareAvailable(this IHubContext<NetworkHub> hub, string version, string channel)
        => hub.Clients.Group("network").SendAsync("FirmwareAvailable", new { version, channel, timestamp = DateTime.UtcNow });

    public static Task AuditEvent(this IHubContext<NetworkHub> hub, string action, string entityType, string? username)
        => hub.Clients.Group("network").SendAsync("AuditEvent", new { action, entityType, username, timestamp = DateTime.UtcNow });
}
