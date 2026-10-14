using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;

namespace MikrotikNetwork.Api.Services;

public class DataRetentionService(IServiceScopeFactory scopeFactory, ILogger<DataRetentionService> logger) : BackgroundService
{
    private static readonly TimeSpan Interval = TimeSpan.FromHours(1);

    // Hypertable name → AppSettings key → default days
    private static readonly (string Table, string SettingsKey, int DefaultDays)[] HypertablePolicies =
    [
        ("TrafficEntries", "retention.traffic.days", 14),
        ("DeviceMetrics", "retention.deviceMetrics.days", 30),
        ("LatencyMeasurements", "retention.latency.days", 30),
        ("DnsQueries", "retention.dnsQueries.days", 30),
    ];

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

        // Sync TimescaleDB retention policies with user-configured values
        await SyncHypertableRetentionPoliciesAsync(db, settings, ct);

        var now = DateTime.UtcNow;
        var geoCutoff = now.AddDays(-ParseDays(settings, "retention.geoTraffic.days", 30));
        var arpCutoff = now.AddDays(-ParseDays(settings, "retention.arpEntries.days", 7));
        var watchdogCheckCutoff = now.AddDays(-ParseDays(settings, "retention.watchdogChecks.days", 30));
        var watchdogEventCutoff = now.AddDays(-ParseDays(settings, "retention.watchdogEvents.days", 365));
        var idsCutoff = now.AddDays(-ParseDays(settings, "retention.ids.days", 90));

        // Non-hypertable data: purge with row-level DELETE
        var g = await db.GeoTrafficSummaries.Where(x => x.BucketTime < geoCutoff).ExecuteDeleteAsync(ct);
        var a = await db.ArpEntries.Where(x => x.LastSeenAt < arpCutoff).ExecuteDeleteAsync(ct);
        var wc = await db.WatchdogChecks.Where(x => x.Timestamp < watchdogCheckCutoff).ExecuteDeleteAsync(ct);
        var we = await db.WatchdogEvents.Where(x => x.Timestamp < watchdogEventCutoff).ExecuteDeleteAsync(ct);
        // Open incidents are never purged, however old their first sighting
        var ids = await db.IdsIncidents.Where(x => x.LastSeenAt < idsCutoff && x.ResolvedAt != null).ExecuteDeleteAsync(ct);
        await db.IdsSuppressions.Where(x => x.ExpiresAt != null && x.ExpiresAt < now).ExecuteDeleteAsync(ct);

        // Icon cache entries carry their own ExpiresAt (set from "retention.iconCache.days"
        // at write time), so no separate cutoff calculation is needed here.
        var i = await db.IconCacheEntries.Where(x => x.ExpiresAt < now).ExecuteDeleteAsync(ct);

        var total = g + a + i + wc + we + ids;
        if (total > 0)
            logger.LogInformation("Data retention purge: deleted {Geo} geo, {Arp} ARP, {Icons} icon cache, {WatchdogChecks} watchdog checks, {WatchdogEvents} watchdog events, {Ids} IDS incidents ({Total} total)",
                g, a, i, wc, we, ids, total);
    }

    private async Task SyncHypertableRetentionPoliciesAsync(
        AppDbContext db, Dictionary<string, string> settings, CancellationToken ct)
    {
        static int ParseDays(Dictionary<string, string> s, string key, int def) => int.TryParse(s.GetValueOrDefault(key), out var v) ? v : def;

        foreach (var (table, settingsKey, defaultDays) in HypertablePolicies)
        {
            var configuredDays = ParseDays(settings, settingsKey, defaultDays);

            try
            {
                // Query the current retention policy interval for this hypertable
                var currentInterval = await db.Database
                    .SqlQueryRaw<int>("""
                        SELECT COALESCE((
                            SELECT FLOOR(EXTRACT(EPOCH FROM (config->>'drop_after')::interval) / 86400)::int
                            FROM timescaledb_information.jobs
                            WHERE hypertable_name = {0}
                              AND proc_name = 'policy_retention'
                            ORDER BY job_id DESC
                            LIMIT 1
                        ), 0) AS "Value"
                        """, table)
                    .SingleAsync(ct);

                if (currentInterval == configuredDays)
                    continue;

                // Policy exists but with wrong interval, or doesn't exist (0) — reset it.
                // Table names are from a hardcoded array; configuredDays is int — no injection risk.
#pragma warning disable EF1002
                await db.Database.ExecuteSqlRawAsync(
                    $"""SELECT remove_retention_policy('"{table}"', if_exists => true);""", ct);
                await db.Database.ExecuteSqlRawAsync(
                    $"""SELECT add_retention_policy('"{table}"', INTERVAL '{configuredDays} days', if_not_exists => true);""", ct);
#pragma warning restore EF1002

                logger.LogInformation(
                    "Updated retention policy for {Table}: {OldDays}d → {NewDays}d",
                    table, currentInterval, configuredDays);
            }
            catch (Exception ex)
            {
                // TimescaleDB extension may not be available (e.g. in tests or plain PostgreSQL)
                logger.LogDebug(ex, "Could not sync retention policy for {Table} — TimescaleDB may not be active", table);
            }
        }
    }
}
