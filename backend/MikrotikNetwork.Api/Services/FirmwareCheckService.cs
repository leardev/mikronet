using System.Text.Json;
using System.Text.RegularExpressions;
using Microsoft.AspNetCore.SignalR;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Periodically checks the Mikrotik changelog page for new RouterOS firmware versions
/// and stores them in the database. Fires alerts when new versions are found.
/// </summary>
public partial class FirmwareCheckService(
    IServiceScopeFactory scopeFactory,
    IHttpClientFactory httpClientFactory,
    AlertService alertService,
    IHubContext<NetworkHub> hub,
    ILogger<FirmwareCheckService> logger) : BackgroundService
{
    private static readonly TimeSpan CheckInterval = TimeSpan.FromHours(6);
    private const string ChangelogUrl = "https://upgrade.mikrotik.com/routeros/LATEST.7";
    private const string ChangelogUrlLts = "https://upgrade.mikrotik.com/routeros/LATEST.7long";

    protected override async Task ExecuteAsync(CancellationToken stoppingToken)
    {
        // Wait before first check
        await Task.Delay(TimeSpan.FromMinutes(2), stoppingToken);

        while (!stoppingToken.IsCancellationRequested)
        {
            try
            {
                await CheckForUpdatesAsync(stoppingToken);
            }
            catch (Exception ex) when (ex is not OperationCanceledException)
            {
                logger.LogWarning(ex, "Firmware check failed");
            }

            await Task.Delay(CheckInterval, stoppingToken);
        }
    }

    private async Task CheckForUpdatesAsync(CancellationToken ct)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
        using var client = httpClientFactory.CreateClient();
        client.Timeout = TimeSpan.FromSeconds(15);

        // Check stable channel
        await CheckChannelAsync(db, client, "stable", ChangelogUrl, ct);

        // Check long-term (LTS) channel
        await CheckChannelAsync(db, client, "long-term", ChangelogUrlLts, ct);

        await db.SaveChangesAsync(ct);
    }

    private async Task CheckChannelAsync(AppDbContext db, HttpClient client, string channel, string url, CancellationToken ct)
    {
        try
        {
            var response = await client.GetStringAsync(url, ct);
            // The LATEST file format is "7.18 1700221125" (version + build timestamp)
            var version = response.Trim().Split('\n')[0].Trim().Split(' ')[0];
            if (string.IsNullOrWhiteSpace(version)) return;

            var exists = await db.FirmwareReleases.AnyAsync(
                f => f.Channel == channel && f.Version == version, ct);

            if (!exists)
            {
                db.FirmwareReleases.Add(new FirmwareRelease
                {
                    Channel = channel,
                    Version = version,
                    ChangelogUrl = $"https://mikrotik.com/download/changelogs/{channel}-release-tree",
                    CheckedAt = DateTime.UtcNow
                });

                // Check if any device is running an older version
                var devices = await db.Devices
                    .Where(d => d.FirmwareVersion != null && d.FirmwareVersion != version)
                    .Select(d => new { d.Name, d.FirmwareVersion })
                    .ToListAsync(ct);

                if (devices.Count > 0)
                {
                    var names = string.Join(", ", devices.Select(d => d.Name));
                    alertService.Enqueue(
                        AlertEventType.FirmwareAvailable,
                        $"RouterOS {version} ({channel}) available. Devices on older firmware: {names}");
                    await hub.FirmwareAvailable(version, channel);
                }

                logger.LogInformation("New RouterOS {Channel} firmware: {Version}", channel, version);
            }
        }
        catch (HttpRequestException ex)
        {
            logger.LogDebug(ex, "Failed to check {Channel} firmware version", channel);
        }
    }
}
