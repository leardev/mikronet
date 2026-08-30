using System.Globalization;
using System.Text.RegularExpressions;
using System.Xml.Linq;
using Microsoft.AspNetCore.SignalR;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Periodically checks the Mikrotik RSS feed for new RouterOS firmware versions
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
    private const string RssFeedUrl = "https://cdn.mikrotik.com/routeros/latest-stable-and-long-term.rss";

    /// <summary>Channels we store; the feed also tags releases as "testing"/"development".</summary>
    public static readonly string[] TrackedChannels = ["stable", "long-term"];

    [GeneratedRegex(@"^RouterOS\s+(\S+)\s+\[([^\]]+)\]$")]
    private static partial Regex TitlePattern();

    /// <summary>
    /// Parses an RSS item title such as "RouterOS 7.21.5 [long-term]" or
    /// "RouterOS 7.24.1 [stable, testing, development]" — a release can be published on several
    /// channels at once. Only <see cref="TrackedChannels"/> are returned. Null when unparseable.
    /// </summary>
    public static (string Version, string[] Channels)? ParseTitle(string title)
    {
        var match = TitlePattern().Match(title.Trim());
        if (!match.Success) return null;

        var channels = match.Groups[2].Value
            .Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
            .Where(c => TrackedChannels.Contains(c))
            .ToArray();

        return (match.Groups[1].Value, channels);
    }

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

        string xml;
        try
        {
            xml = await client.GetStringAsync(RssFeedUrl, ct);
        }
        catch (HttpRequestException ex)
        {
            logger.LogDebug(ex, "Failed to fetch firmware RSS feed");
            return;
        }

        var doc = XDocument.Parse(xml);
        var items = doc.Descendants("item");

        foreach (var item in items)
        {
            var title = item.Element("title")?.Value?.Trim();
            if (string.IsNullOrEmpty(title)) continue;

            if (ParseTitle(title) is not { } parsed) continue;
            var (version, channels) = parsed;
            if (channels.Length == 0) continue;

            var link = item.Element("link")?.Value?.Trim();
            DateTime? releaseDate = null;
            var pubDateStr = item.Element("pubDate")?.Value?.Trim();
            if (!string.IsNullOrEmpty(pubDateStr) &&
                DateTimeOffset.TryParseExact(pubDateStr, "ddd, dd MMM yyyy HH:mm:ss zzz",
                    CultureInfo.InvariantCulture, DateTimeStyles.None, out var dto))
            {
                releaseDate = dto.UtcDateTime;
            }

            foreach (var channel in channels)
            {
                var exists = await db.FirmwareReleases.AnyAsync(
                    f => f.Channel == channel && f.Version == version, ct);

                if (!exists)
                {
                    db.FirmwareReleases.Add(new FirmwareRelease
                    {
                        Channel = channel,
                        Version = version,
                        ChangelogUrl = link,
                        ReleaseDate = releaseDate,
                        CheckedAt = DateTime.UtcNow
                    });

                    logger.LogInformation("New RouterOS {Channel} firmware: {Version}", channel, version);
                }
            }
        }

        await db.SaveChangesAsync(ct);

        // Drop rows written before the feed started listing several channels per release
        // (they carry channels like "stable, testing, development" and match no lookup).
        var stale = await db.FirmwareReleases
            .Where(f => !TrackedChannels.Contains(f.Channel))
            .ExecuteDeleteAsync(ct);
        if (stale > 0) logger.LogInformation("Removed {Count} firmware rows with unrecognised channels", stale);

        // After saving, check if any devices are outdated
        await CheckForOutdatedDevicesAsync(db, ct);
    }

    private async Task CheckForOutdatedDevicesAsync(AppDbContext db, CancellationToken ct)
    {
        var releases = await db.FirmwareReleases
            .Select(f => new { f.Channel, f.Version })
            .ToListAsync(ct);

        var latestStable = RouterOsVersion.Latest(releases.Where(r => r.Channel == "stable").Select(r => r.Version));
        var latestLts = RouterOsVersion.Latest(releases.Where(r => r.Channel == "long-term").Select(r => r.Version));

        if (latestStable is null && latestLts is null) return;

        var devices = await db.Devices
            .Where(d => d.FirmwareVersion != null &&
                        (d.DeviceType == DeviceType.RouterOsRouter || d.DeviceType == DeviceType.RouterOsSwitch))
            .Select(d => new { d.Name, d.FirmwareVersion })
            .ToListAsync(ct);

        var outdated = devices.Where(d =>
        {
            var ver = d.FirmwareVersion!.Split(' ')[0];
            return RouterOsVersion.IsOutdated(ver, latestStable, latestLts);
        }).ToList();

        if (outdated.Count > 0)
        {
            var names = string.Join(", ", outdated.Select(d => d.Name));
            var version = latestStable ?? latestLts!;
            var channel = latestStable is not null ? "stable" : "long-term";
            alertService.Enqueue(
                AlertEventType.FirmwareAvailable,
                $"RouterOS {version} ({channel}) available. Devices on older firmware: {names}");
            await hub.FirmwareAvailable(version, channel);
        }
    }
}
