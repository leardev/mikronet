using System.Globalization;
using System.Text;
using System.Text.Json;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Generates periodic (default weekly) network summary reports in the style of the
/// FRITZ!Box "info mail": daily data-volume breakdown, WAN uptime/outage events, top
/// applications/clients, and newly-seen devices — plus a per-device breakdown.
/// Reports are persisted (browsable in the UI) and optionally emailed.
/// </summary>
public class NetworkReportService(
    IServiceScopeFactory scopeFactory,
    ILogger<NetworkReportService> logger,
    ModuleSettings? modules = null) : BackgroundService
{
    private static readonly TimeSpan CheckInterval = TimeSpan.FromHours(1);
    private static readonly TimeSpan ReportPeriod = TimeSpan.FromDays(7);

    protected override async Task ExecuteAsync(CancellationToken stoppingToken)
    {
        await Task.Delay(TimeSpan.FromMinutes(2), stoppingToken);

        while (!stoppingToken.IsCancellationRequested)
        {
            try
            {
                if (modules == null || (await modules.GetAsync(stoppingToken)).Reports)
                    await GenerateDueReportsAsync(DateTime.UtcNow, stoppingToken);
            }
            catch (Exception ex) when (ex is not OperationCanceledException)
            {
                logger.LogError(ex, "Weekly report generation failed");
            }

            await Task.Delay(CheckInterval, stoppingToken);
        }
    }

    /// <summary>Generates any 7-day periods that have elapsed since the last scheduled network-wide report.</summary>
    public async Task GenerateDueReportsAsync(DateTime utcNow, CancellationToken ct = default)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
        var now = utcNow.Date;

        while (true)
        {
            var last = await db.NetworkReports
                .Where(r => r.DeviceId == null && !r.IsManual)
                .OrderByDescending(r => r.PeriodEnd)
                .FirstOrDefaultAsync(ct);

            var periodStart = last is null ? now.Subtract(ReportPeriod) : NextMidnight(last.PeriodEnd);
            var periodEnd = periodStart.Add(ReportPeriod);
            if (periodEnd > now) break;

            await GenerateReportsForPeriodAsync(db, periodStart, periodEnd, isManual: false, ct);
        }
    }

    /// <summary>
    /// Scheduled periods run midnight to midnight. A chain that drifted off midnight (manual runs
    /// used to be chained from) snaps forward to the next midnight: skipping a few hours once is
    /// better than double-counting them in two reports.
    /// </summary>
    private static DateTime NextMidnight(DateTime value) =>
        value.TimeOfDay == TimeSpan.Zero ? value : value.Date.AddDays(1);

    /// <summary>Generates a report for an explicit period right now (used by the admin "Generate now" action).</summary>
    public async Task<Guid> GenerateNowAsync(CancellationToken ct = default)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
        var periodEnd = DateTime.UtcNow;
        var periodStart = periodEnd.Subtract(ReportPeriod);
        return await GenerateReportsForPeriodAsync(db, periodStart, periodEnd, isManual: true, ct);
    }

    private async Task<Guid> GenerateReportsForPeriodAsync(AppDbContext db, DateTime periodStart, DateTime periodEnd, bool isManual, CancellationToken ct)
    {
        var networkData = await BuildReportDataAsync(db, null, periodStart, periodEnd, ct);
        var networkReport = new NetworkReport
        {
            Id = Guid.NewGuid(),
            DeviceId = null,
            PeriodStart = periodStart,
            PeriodEnd = periodEnd,
            GeneratedAt = DateTime.UtcNow,
            DataJson = JsonSerializer.Serialize(networkData),
            IsManual = isManual,
        };
        db.NetworkReports.Add(networkReport);

        var devices = await db.Devices.ToListAsync(ct);
        var perDevice = new List<(Device Device, NetworkReportDataDto Data)>();
        foreach (var device in devices)
        {
            var deviceData = await BuildReportDataAsync(db, device, periodStart, periodEnd, ct);
            perDevice.Add((device, deviceData));
            db.NetworkReports.Add(new NetworkReport
            {
                Id = Guid.NewGuid(),
                DeviceId = device.Id,
                PeriodStart = periodStart,
                PeriodEnd = periodEnd,
                GeneratedAt = DateTime.UtcNow,
                DataJson = JsonSerializer.Serialize(deviceData),
                IsManual = isManual,
            });
        }

        await db.SaveChangesAsync(ct);

        try
        {
            await MaybeSendEmailAsync(db, networkReport.Id, networkData, perDevice, periodStart, periodEnd, ct);
        }
        catch (Exception ex)
        {
            logger.LogWarning(ex, "Failed to email weekly network report");
        }

        return networkReport.Id;
    }

    private static async Task<NetworkReportDataDto> BuildReportDataAsync(
        AppDbContext db, Device? device, DateTime periodStart, DateTime periodEnd, CancellationToken ct)
    {
        var deviceId = device?.Id;

        var (daily, totalTx, totalRx) = await ComputeDailyVolumeAsync(db, periodStart, periodEnd, deviceId, ct);
        var topApps = await ComputeTopApplicationsAsync(db, periodStart, periodEnd, deviceId, ct);
        var topClients = await ComputeTopClientsAsync(db, periodStart, periodEnd, deviceId, ct);
        var (avgCpu, peakCpu) = await ComputeCpuStatsAsync(db, deviceId, periodStart, periodEnd, ct);

        double? uptimePercent = null;
        var outages = new List<OutageEventDto>();
        List<NewDeviceDto> newDevices = [];
        double? avgMemoryPercent = null;

        if (device is null)
        {
            (uptimePercent, outages) = await ComputeWanUptimeAsync(db, periodStart, periodEnd, ct);
            newDevices = await ComputeNewDevicesAsync(db, periodStart, periodEnd, ct);
        }
        else
        {
            (uptimePercent, outages) = await ComputeDeviceUptimeAsync(db, device.Id, periodStart, periodEnd, device.PollingIntervalSeconds, ct);
            avgMemoryPercent = await ComputeAvgMemoryPercentAsync(db, device.Id, device.MemoryTotal, periodStart, periodEnd, ct);
        }

        return new NetworkReportDataDto(
            DailyVolume: daily,
            TotalTxBytes: totalTx,
            TotalRxBytes: totalRx,
            UptimePercent: uptimePercent,
            OutageCount: outages.Count,
            OutageMinutesTotal: outages.Sum(o => o.DurationMinutes),
            Outages: outages.OrderByDescending(o => o.DurationMinutes).Take(20).ToList(),
            TopApplications: topApps,
            TopClients: topClients,
            NewDevices: newDevices,
            AvgCpuUsage: avgCpu,
            PeakCpuUsage: peakCpu,
            AvgMemoryUsedPercent: avgMemoryPercent
        );
    }

    private static async Task<(List<DailyVolumeDto> Daily, long TotalTx, long TotalRx)> ComputeDailyVolumeAsync(
        AppDbContext db, DateTime start, DateTime end, Guid? deviceId, CancellationToken ct)
    {
        var q = db.TrafficEntries.Where(t => t.Timestamp >= start && t.Timestamp < end && !t.IsRouterOriginated);
        if (deviceId.HasValue) q = q.Where(t => t.DeviceId == deviceId.Value);

        var grouped = await q.GroupBy(t => t.Timestamp.Date)
            .Select(g => new { Date = g.Key, Tx = g.Sum(x => x.TxBytes), Rx = g.Sum(x => x.RxBytes) })
            .ToListAsync(ct);
        var byDate = grouped.ToDictionary(g => DateOnly.FromDateTime(g.Date), g => (g.Tx, g.Rx));

        var daily = new List<DailyVolumeDto>();
        var firstDay = DateOnly.FromDateTime(start.Date);
        var lastDay = DateOnly.FromDateTime(end.Date.AddDays(-1)); // end is exclusive
        for (var d = firstDay; d <= lastDay; d = d.AddDays(1))
        {
            byDate.TryGetValue(d, out var v);
            daily.Add(new DailyVolumeDto(d, v.Tx, v.Rx));
        }

        return (daily, grouped.Sum(g => g.Tx), grouped.Sum(g => g.Rx));
    }

    private static async Task<List<TopAppDto>> ComputeTopApplicationsAsync(
        AppDbContext db, DateTime start, DateTime end, Guid? deviceId, CancellationToken ct, int take = 10)
    {
        var q = db.TrafficEntries.Where(t => t.Timestamp >= start && t.Timestamp < end && !t.IsRouterOriginated);
        if (deviceId.HasValue) q = q.Where(t => t.DeviceId == deviceId.Value);

        var grouped = await q.GroupBy(t => t.Application)
            .Select(g => new { Application = g.Key, Tx = g.Sum(x => x.TxBytes), Rx = g.Sum(x => x.RxBytes) })
            .ToListAsync(ct);

        return grouped
            .OrderByDescending(a => a.Tx + a.Rx)
            .Take(take)
            .Select(a => new TopAppDto(a.Application, a.Tx, a.Rx))
            .ToList();
    }

    private static async Task<List<TopClientDto>> ComputeTopClientsAsync(
        AppDbContext db, DateTime start, DateTime end, Guid? deviceId, CancellationToken ct, int take = 10)
    {
        var q = db.TrafficEntries.Where(t => t.Timestamp >= start && t.Timestamp < end && !t.IsRouterOriginated && t.SourceMac != null);
        if (deviceId.HasValue) q = q.Where(t => t.DeviceId == deviceId.Value);

        var grouped = await q.GroupBy(t => t.SourceMac)
            .Select(g => new { Mac = g.Key!, Tx = g.Sum(x => x.TxBytes), Rx = g.Sum(x => x.RxBytes) })
            .ToListAsync(ct);

        var top = grouped.OrderByDescending(g => g.Tx + g.Rx).Take(take).ToList();
        if (top.Count == 0) return [];

        var macs = top.Select(t => t.Mac).ToList();
        var clients = await db.Clients
            .Where(c => macs.Contains(c.MacAddress))
            .Select(c => new { c.MacAddress, c.DisplayName, c.Hostname, c.IpAddress })
            .ToListAsync(ct);
        var clientMap = clients.ToDictionary(c => c.MacAddress);

        return top.Select(t =>
        {
            clientMap.TryGetValue(t.Mac, out var c);
            return new TopClientDto(t.Mac, c?.DisplayName ?? c?.Hostname, c?.IpAddress, t.Tx, t.Rx);
        }).ToList();
    }

    private static async Task<List<NewDeviceDto>> ComputeNewDevicesAsync(AppDbContext db, DateTime start, DateTime end, CancellationToken ct)
    {
        return await db.Clients
            .Where(c => c.FirstSeenAt >= start && c.FirstSeenAt < end)
            .OrderBy(c => c.FirstSeenAt)
            .Select(c => new NewDeviceDto(c.MacAddress, c.DisplayName ?? c.Hostname, c.IpAddress, c.FirstSeenAt))
            .Take(50)
            .ToListAsync(ct);
    }

    private static async Task<(double? UptimePercent, List<OutageEventDto> Outages)> ComputeWanUptimeAsync(
        AppDbContext db, DateTime start, DateTime end, CancellationToken ct)
    {
        var hostIds = await db.MonitoredHosts.Where(h => h.Enabled).Select(h => h.Id).ToListAsync(ct);
        if (hostIds.Count == 0) return (null, []);

        var samples = await db.LatencyMeasurements
            .Where(l => hostIds.Contains(l.MonitoredHostId) && l.Timestamp >= start && l.Timestamp < end)
            .Select(l => new { l.Timestamp, l.IsTimeout })
            .ToListAsync(ct);
        if (samples.Count == 0) return (null, []);

        // Bucket to the minute: "up" if any monitored host succeeded that minute, "down" if all timed out.
        var buckets = samples
            .GroupBy(s => new DateTime(s.Timestamp.Year, s.Timestamp.Month, s.Timestamp.Day, s.Timestamp.Hour, s.Timestamp.Minute, 0, DateTimeKind.Utc))
            .Select(g => new { Minute = g.Key, Up = g.Any(x => !x.IsTimeout) })
            .OrderBy(g => g.Minute)
            .ToList();

        var upCount = buckets.Count(b => b.Up);
        var uptimePercent = 100.0 * upCount / buckets.Count;

        var outages = new List<OutageEventDto>();
        DateTime? outageStart = null;
        DateTime? lastDownMinute = null;
        foreach (var b in buckets)
        {
            if (!b.Up)
            {
                outageStart ??= b.Minute;
                lastDownMinute = b.Minute;
            }
            else if (outageStart.HasValue)
            {
                var outageEnd = lastDownMinute!.Value.AddMinutes(1);
                outages.Add(new OutageEventDto(outageStart.Value, outageEnd, (outageEnd - outageStart.Value).TotalMinutes));
                outageStart = null;
            }
        }
        if (outageStart.HasValue)
        {
            var outageEnd = lastDownMinute!.Value.AddMinutes(1);
            outages.Add(new OutageEventDto(outageStart.Value, outageEnd, (outageEnd - outageStart.Value).TotalMinutes));
        }

        return (uptimePercent, outages);
    }

    private static async Task<(double? UptimePercent, List<OutageEventDto> Outages)> ComputeDeviceUptimeAsync(
        AppDbContext db, Guid deviceId, DateTime start, DateTime end, int pollingIntervalSeconds, CancellationToken ct)
    {
        // Device availability is derived from gaps in the DeviceMetric polling history rather than
        // a dedicated outage log — a gap much larger than the configured polling interval means
        // polling failed (device offline/unreachable) for that stretch.
        var timestamps = await db.DeviceMetrics
            .Where(m => m.DeviceId == deviceId && m.Timestamp >= start && m.Timestamp < end)
            .OrderBy(m => m.Timestamp)
            .Select(m => m.Timestamp)
            .ToListAsync(ct);
        if (timestamps.Count == 0) return (null, []);

        var gapThreshold = TimeSpan.FromSeconds(Math.Max(pollingIntervalSeconds * 4, 30));
        var periodEndCapped = end > DateTime.UtcNow ? DateTime.UtcNow : end;
        var outages = new List<OutageEventDto>();
        var totalDown = TimeSpan.Zero;

        if (timestamps[0] - start > gapThreshold)
        {
            outages.Add(new OutageEventDto(start, timestamps[0], (timestamps[0] - start).TotalMinutes));
            totalDown += timestamps[0] - start;
        }

        for (var i = 1; i < timestamps.Count; i++)
        {
            var gap = timestamps[i] - timestamps[i - 1];
            if (gap > gapThreshold)
            {
                outages.Add(new OutageEventDto(timestamps[i - 1], timestamps[i], gap.TotalMinutes));
                totalDown += gap;
            }
        }

        if (periodEndCapped - timestamps[^1] > gapThreshold)
        {
            outages.Add(new OutageEventDto(timestamps[^1], periodEndCapped, (periodEndCapped - timestamps[^1]).TotalMinutes));
            totalDown += periodEndCapped - timestamps[^1];
        }

        var totalPeriod = periodEndCapped - start;
        var uptimePercent = totalPeriod.TotalSeconds > 0 ? 100.0 * (1 - totalDown.TotalSeconds / totalPeriod.TotalSeconds) : 0;
        return (Math.Clamp(uptimePercent, 0, 100), outages);
    }

    private static async Task<(double? Avg, double? Peak)> ComputeCpuStatsAsync(
        AppDbContext db, Guid? deviceId, DateTime start, DateTime end, CancellationToken ct)
    {
        var q = db.DeviceMetrics.Where(m => m.Timestamp >= start && m.Timestamp < end && m.CpuUsage != null);
        if (deviceId.HasValue) q = q.Where(m => m.DeviceId == deviceId.Value);

        var result = await q
            .GroupBy(_ => 1)
            .Select(g => new { Avg = g.Average(m => m.CpuUsage!.Value), Peak = g.Max(m => m.CpuUsage!.Value) })
            .FirstOrDefaultAsync(ct);

        return result is null ? (null, null) : (result.Avg, result.Peak);
    }

    private static async Task<double?> ComputeAvgMemoryPercentAsync(
        AppDbContext db, Guid deviceId, long? memoryTotal, DateTime start, DateTime end, CancellationToken ct)
    {
        if (memoryTotal is null or 0) return null;

        var avgUsed = await db.DeviceMetrics
            .Where(m => m.DeviceId == deviceId && m.Timestamp >= start && m.Timestamp < end && m.MemoryUsed != null)
            .Select(m => (double)m.MemoryUsed!.Value)
            .DefaultIfEmpty()
            .AverageAsync(ct);

        return avgUsed > 0 ? 100.0 * avgUsed / memoryTotal.Value : null;
    }

    private static async Task MaybeSendEmailAsync(
        AppDbContext db, Guid networkReportId, NetworkReportDataDto networkData,
        List<(Device Device, NetworkReportDataDto Data)> perDevice,
        DateTime periodStart, DateTime periodEnd, CancellationToken ct)
    {
        var settings = await db.AppSettings
            .Where(s => s.Key.StartsWith("reports.") || s.Key.StartsWith("alert.smtp."))
            .ToDictionaryAsync(s => s.Key, s => s.Value, ct);

        if (settings.GetValueOrDefault("reports.enabled") != "true") return;
        var to = settings.GetValueOrDefault("reports.email.to");
        if (string.IsNullOrWhiteSpace(to)) return;

        var host = settings.GetValueOrDefault("alert.smtp.host");
        var from = settings.GetValueOrDefault("alert.smtp.from");
        if (string.IsNullOrWhiteSpace(host) || string.IsNullOrWhiteSpace(from)) return;

        var port = int.TryParse(settings.GetValueOrDefault("alert.smtp.port", "587"), out var p) ? p : 587;
        var username = settings.GetValueOrDefault("alert.smtp.username", "");
        var password = settings.GetValueOrDefault("alert.smtp.password", "");
        var useSsl = settings.GetValueOrDefault("alert.smtp.ssl", "true") == "true";

        var html = BuildEmailHtml(networkData, perDevice, periodStart, periodEnd);

        using var smtpClient = new System.Net.Mail.SmtpClient(host, port)
        {
            EnableSsl = useSsl,
            Credentials = string.IsNullOrEmpty(username) ? null : new System.Net.NetworkCredential(username, password)
        };
        var mailMessage = new System.Net.Mail.MailMessage(from, to,
            $"[MikroNet] Weekly network report ({periodStart:MMM d} - {periodEnd:MMM d})", html)
        {
            IsBodyHtml = true
        };
        await smtpClient.SendMailAsync(mailMessage, ct);

        var reports = await db.NetworkReports
            .Where(r => r.PeriodStart == periodStart && r.PeriodEnd == periodEnd)
            .ToListAsync(ct);
        foreach (var r in reports) r.Emailed = true;
        await db.SaveChangesAsync(ct);
    }

    private static string BuildEmailHtml(
        NetworkReportDataDto networkData, List<(Device Device, NetworkReportDataDto Data)> perDevice,
        DateTime periodStart, DateTime periodEnd)
    {
        static string FormatBytes(long bytes)
        {
            string[] units = ["B", "KB", "MB", "GB", "TB"];
            double v = bytes;
            var i = 0;
            while (v >= 1024 && i < units.Length - 1) { v /= 1024; i++; }
            return $"{v.ToString("F1", CultureInfo.InvariantCulture)} {units[i]}";
        }

        var sb = new StringBuilder();
        sb.Append("<div style=\"font-family:Segoe UI,Arial,sans-serif;color:#1a1a1a;max-width:640px\">");
        sb.Append($"<h2 style=\"margin-bottom:0\">Weekly Network Report</h2>");
        sb.Append($"<p style=\"color:#666;margin-top:4px\">{periodStart:MMM d, yyyy} &ndash; {periodEnd:MMM d, yyyy}</p>");

        sb.Append("<h3>Network summary</h3><table style=\"border-collapse:collapse;width:100%\">");
        sb.Append(Row("Total data transferred", $"{FormatBytes(networkData.TotalTxBytes)} up / {FormatBytes(networkData.TotalRxBytes)} down"));
        if (networkData.UptimePercent.HasValue)
            sb.Append(Row("Internet uptime", $"{networkData.UptimePercent.Value:F2}% ({networkData.OutageCount} interruption(s), {networkData.OutageMinutesTotal:F0} min total)"));
        sb.Append("</table>");

        sb.Append("<h3>Daily data volume</h3><table style=\"border-collapse:collapse;width:100%;font-size:13px\">");
        sb.Append("<tr><th style=\"text-align:left;padding:4px 8px\">Day</th><th style=\"text-align:right;padding:4px 8px\">Up</th><th style=\"text-align:right;padding:4px 8px\">Down</th></tr>");
        foreach (var d in networkData.DailyVolume)
            sb.Append($"<tr><td style=\"padding:4px 8px\">{d.Date:ddd MMM d}</td><td style=\"text-align:right;padding:4px 8px\">{FormatBytes(d.TxBytes)}</td><td style=\"text-align:right;padding:4px 8px\">{FormatBytes(d.RxBytes)}</td></tr>");
        sb.Append("</table>");

        if (networkData.TopApplications.Count > 0)
        {
            sb.Append("<h3>Top applications</h3><table style=\"border-collapse:collapse;width:100%;font-size:13px\">");
            foreach (var a in networkData.TopApplications.Take(5))
                sb.Append($"<tr><td style=\"padding:4px 8px\">{a.Application}</td><td style=\"text-align:right;padding:4px 8px\">{FormatBytes(a.TxBytes + a.RxBytes)}</td></tr>");
            sb.Append("</table>");
        }

        if (networkData.NewDevices.Count > 0)
        {
            sb.Append("<h3>New devices seen</h3><table style=\"border-collapse:collapse;width:100%;font-size:13px\">");
            foreach (var nd in networkData.NewDevices.Take(10))
                sb.Append($"<tr><td style=\"padding:4px 8px\">{nd.DisplayName ?? nd.MacAddress}</td><td style=\"padding:4px 8px\">{nd.IpAddress}</td><td style=\"padding:4px 8px\">{nd.FirstSeenAt:MMM d, HH:mm}</td></tr>");
            sb.Append("</table>");
        }

        if (perDevice.Count > 0)
        {
            sb.Append("<h3>Per-device breakdown</h3><table style=\"border-collapse:collapse;width:100%;font-size:13px\">");
            sb.Append("<tr><th style=\"text-align:left;padding:4px 8px\">Device</th><th style=\"text-align:right;padding:4px 8px\">Data</th><th style=\"text-align:right;padding:4px 8px\">Uptime</th><th style=\"text-align:right;padding:4px 8px\">Avg CPU</th></tr>");
            foreach (var (device, data) in perDevice)
            {
                var uptime = data.UptimePercent.HasValue ? $"{data.UptimePercent.Value:F1}%" : "-";
                var cpu = data.AvgCpuUsage.HasValue ? $"{data.AvgCpuUsage.Value:F0}%" : "-";
                sb.Append($"<tr><td style=\"padding:4px 8px\">{device.Name}</td><td style=\"text-align:right;padding:4px 8px\">{FormatBytes(data.TotalTxBytes + data.TotalRxBytes)}</td><td style=\"text-align:right;padding:4px 8px\">{uptime}</td><td style=\"text-align:right;padding:4px 8px\">{cpu}</td></tr>");
            }
            sb.Append("</table>");
        }

        sb.Append("<p style=\"color:#999;font-size:12px;margin-top:24px\">Sent automatically by MikroNet.</p>");
        sb.Append("</div>");
        return sb.ToString();

        static string Row(string label, string value) =>
            $"<tr><td style=\"padding:4px 8px;color:#666\">{label}</td><td style=\"padding:4px 8px;text-align:right;font-weight:600\">{value}</td></tr>";
    }
}
