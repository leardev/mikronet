using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;

namespace MikrotikNetwork.Api.Services;

public class DataRetentionService(IServiceScopeFactory scopeFactory, ILogger<DataRetentionService> logger) : BackgroundService
{
    private static readonly TimeSpan Interval = TimeSpan.FromHours(1);

    protected override async Task ExecuteAsync(CancellationToken stoppingToken)
    {
        // Wait a bit on startup so migrations finish first
        await Task.Delay(TimeSpan.FromSeconds(30), stoppingToken);

        while (!stoppingToken.IsCancellationRequested)
        {
            try
            {
                await PurgeExpiredDataAsync(stoppingToken);
            }
            catch (Exception ex) when (ex is not OperationCanceledException)
            {
                logger.LogError(ex, "Data retention purge failed");
            }

            await Task.Delay(Interval, stoppingToken);
        }
    }

    private async Task PurgeExpiredDataAsync(CancellationToken ct)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();

        var settings = await db.AppSettings.ToDictionaryAsync(s => s.Key, s => s.Value, ct);
        static int ParseDays(Dictionary<string, string> s, string key, int def) => int.TryParse(s.GetValueOrDefault(key), out var v) ? v : def;

        var now = DateTime.UtcNow;
        var metricsCutoff = now.AddDays(-ParseDays(settings, "retention.deviceMetrics.days", 30));
        var latencyCutoff = now.AddDays(-ParseDays(settings, "retention.latency.days", 30));
        var trafficCutoff = now.AddDays(-ParseDays(settings, "retention.traffic.days", 14));
        var geoCutoff = now.AddDays(-ParseDays(settings, "retention.geoTraffic.days", 30));
        var arpCutoff = now.AddDays(-ParseDays(settings, "retention.arpEntries.days", 7));
        var dnsCutoff = now.AddDays(-ParseDays(settings, "retention.dnsQueries.days", 30));

        var m = await db.DeviceMetrics.Where(x => x.Timestamp < metricsCutoff).ExecuteDeleteAsync(ct);
        var l = await db.LatencyMeasurements.Where(x => x.Timestamp < latencyCutoff).ExecuteDeleteAsync(ct);
        var t = await db.TrafficEntries.Where(x => x.Timestamp < trafficCutoff).ExecuteDeleteAsync(ct);
        var g = await db.GeoTrafficSummaries.Where(x => x.BucketTime < geoCutoff).ExecuteDeleteAsync(ct);
        var a = await db.ArpEntries.Where(x => x.LastSeenAt < arpCutoff).ExecuteDeleteAsync(ct);
        var d = await db.DnsQueries.Where(x => x.Timestamp < dnsCutoff).ExecuteDeleteAsync(ct);

        var total = m + l + t + g + a + d;
        if (total > 0)
            logger.LogInformation("Data retention purge: deleted {Metrics} metrics, {Latency} latency, {Traffic} traffic, {Geo} geo, {Arp} ARP, {Dns} DNS ({Total} total)",
                m, l, t, g, a, d, total);
    }
}
