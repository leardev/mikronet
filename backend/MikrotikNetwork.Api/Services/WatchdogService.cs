using System.Net;
using System.Net.NetworkInformation;
using System.Net.Sockets;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Periodically resolves DNS and pings the configured watchdog targets, records every result and
/// turns differences against the previous result into <see cref="WatchdogEvent"/> timeline entries
/// plus alerts.
/// </summary>
public class WatchdogService(
    IServiceScopeFactory scopeFactory,
    AlertService alertService,
    ILogger<WatchdogService> logger) : BackgroundService
{
    private const int PingSamples = 3;
    private const int MinWindowSamples = 3;
    private const int DnsAttempts = 3;
    private static readonly TimeSpan TickInterval = TimeSpan.FromSeconds(5);
    private static readonly TimeSpan PingTimeout = TimeSpan.FromSeconds(3);
    private static readonly TimeSpan DnsRetryDelay = TimeSpan.FromMilliseconds(400);
    private static readonly TimeSpan ConfirmDelay = TimeSpan.FromSeconds(3);

    protected override async Task ExecuteAsync(CancellationToken stoppingToken)
    {
        // Let migrations finish before touching the tables.
        await Task.Delay(TimeSpan.FromSeconds(10), stoppingToken);

        while (!stoppingToken.IsCancellationRequested)
        {
            try
            {
                await RunDueChecksAsync(stoppingToken);
            }
            catch (Exception ex) when (ex is not OperationCanceledException)
            {
                logger.LogError(ex, "Watchdog cycle failed");
            }

            await Task.Delay(TickInterval, stoppingToken);
        }
    }

    /// <summary>Runs one target immediately, bypassing its schedule. Returns false if it does not exist.</summary>
    public async Task<bool> RunSingleCheckAsync(Guid targetId, CancellationToken ct)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();

        var target = await db.WatchdogTargets.FirstOrDefaultAsync(t => t.Id == targetId, ct);
        if (target is null) return false;

        await CheckTargetAsync(db, target, ct);
        await db.SaveChangesAsync(ct);
        return true;
    }

    private async Task RunDueChecksAsync(CancellationToken ct)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();

        var now = DateTime.UtcNow;
        var targets = await db.WatchdogTargets.Where(t => t.Enabled).ToListAsync(ct);
        var due = targets
            .Where(t => t.LastCheckedAt is null
                        || now - t.LastCheckedAt.Value >= TimeSpan.FromSeconds(Math.Max(10, t.CheckIntervalSeconds)))
            .ToList();

        if (due.Count == 0) return;

        foreach (var target in due)
            await CheckTargetAsync(db, target, ct);

        await db.SaveChangesAsync(ct);
    }

    private async Task CheckTargetAsync(AppDbContext db, WatchdogTarget target, CancellationToken ct)
    {
        var probe = await ProbeAsync(target, ct);

        // Resolvers drop answers now and then; re-probe before believing anything changed so a
        // single flaky lookup is not reported as a DNS change or an outage.
        if (NeedsConfirmation(target, probe))
        {
            logger.LogDebug("Watchdog re-checking {Host} to confirm {Value}", target.Hostname, probe.Value ?? probe.Error);
            await Task.Delay(ConfirmDelay, ct);
            probe = await ProbeAsync(target, ct);
        }

        var now = DateTime.UtcNow;
        var check = new WatchdogCheck
        {
            WatchdogTargetId = target.Id,
            Timestamp = now,
            Success = probe.Success,
            LatencyMs = probe.LatencyMs,
            Value = Truncate(probe.Value, 2000),
            Error = Truncate(probe.Error, 500)
        };
        db.WatchdogChecks.Add(check);

        var wasFirstCheck = target.LastCheckedAt is null;
        var previousValue = target.LastValue;
        var previouslyUp = target.LastSuccess;

        target.LastCheckedAt = now;
        target.LastSuccess = probe.Success;
        target.LastError = Truncate(probe.Error, 500);
        if (probe.LatencyMs.HasValue) target.LastLatencyMs = probe.LatencyMs;
        if (probe.Success) target.LastValue = Truncate(probe.Value, 2000);

        if (!probe.Success)
        {
            if (previouslyUp || wasFirstCheck)
            {
                RecordEvent(db, target, WatchdogEventKind.Unreachable, previousValue, null,
                    $"{target.Label} ({target.Hostname}) check failed: {probe.Error ?? "unknown error"}",
                    AlertEventType.WatchdogUnreachable, now);
            }
            return;
        }

        if (!previouslyUp && !wasFirstCheck)
        {
            RecordEvent(db, target, WatchdogEventKind.Recovered, null, probe.Value,
                $"{target.Label} ({target.Hostname}) recovered",
                AlertEventType.WatchdogRecovered, now);
        }

        if (wasFirstCheck || previousValue is null)
        {
            RecordEvent(db, target, WatchdogEventKind.Baseline, null, probe.Value,
                $"{target.Label} ({target.Hostname}) baseline recorded", null, now);
            return;
        }

        switch (target.CheckType)
        {
            case WatchdogCheckType.Dns when probe.Value != previousValue:
                RecordEvent(db, target, WatchdogEventKind.DnsChanged, previousValue, probe.Value,
                    $"{target.Label} ({target.Hostname}) DNS records changed",
                    AlertEventType.WatchdogDnsChanged, now);
                break;

            case WatchdogCheckType.Ping:
                await EvaluateLatencyWindowsAsync(db, target, now, ct);
                break;
        }
    }

    /// <summary>
    /// Compares the average latency of the last window against the window before it and raises a
    /// LatencyChanged event when the relative difference exceeds the target's threshold.
    /// </summary>
    private async Task EvaluateLatencyWindowsAsync(AppDbContext db, WatchdogTarget target, DateTime now, CancellationToken ct)
    {
        var window = TimeSpan.FromMinutes(Math.Max(1, target.LatencyWindowMinutes));

        // Only one verdict per window, otherwise every check inside an elevated window fires again.
        if (target.LastChangedAt is not null && now - target.LastChangedAt.Value < window) return;

        var since = now - window - window;
        var samples = await db.WatchdogChecks
            .Where(c => c.WatchdogTargetId == target.Id && c.Timestamp >= since && c.Success && c.LatencyMs != null)
            .Select(c => new { c.Timestamp, c.LatencyMs })
            .ToListAsync(ct);

        var boundary = now - window;
        var current = samples.Where(s => s.Timestamp >= boundary).Select(s => s.LatencyMs!.Value).ToList();
        var previous = samples.Where(s => s.Timestamp < boundary).Select(s => s.LatencyMs!.Value).ToList();

        if (current.Count < MinWindowSamples || previous.Count < MinWindowSamples) return;

        var currentAvg = current.Average();
        var previousAvg = previous.Average();
        if (previousAvg <= 0) return;

        var changePercent = Math.Abs(currentAvg - previousAvg) / previousAvg * 100;
        if (changePercent < target.LatencyChangePercent) return;

        var direction = currentAvg > previousAvg ? "increased" : "dropped";
        RecordEvent(db, target, WatchdogEventKind.LatencyChanged,
            $"{previousAvg:F1} ms", $"{currentAvg:F1} ms",
            $"Latency to {target.Hostname} {direction} {changePercent:F0}% over {target.LatencyWindowMinutes}m "
            + $"({previousAvg:F1} ms → {currentAvg:F1} ms)",
            AlertEventType.WatchdogLatencyChanged, now);
    }

    private void RecordEvent(
        AppDbContext db, WatchdogTarget target, WatchdogEventKind kind,
        string? previousValue, string? currentValue, string message,
        AlertEventType? alertEventType, DateTime timestamp)
    {
        db.WatchdogEvents.Add(new WatchdogEvent
        {
            WatchdogTargetId = target.Id,
            Timestamp = timestamp,
            CheckType = target.CheckType,
            Kind = kind,
            PreviousValue = Truncate(previousValue, 2000),
            CurrentValue = Truncate(currentValue, 2000),
            Message = Truncate(message, 500) ?? string.Empty
        });

        target.LastChangedAt = timestamp;

        if (alertEventType.HasValue)
            alertService.Enqueue(alertEventType.Value, message, target.Id.ToString(),
                WatchdogValueDiff.Render(target.CheckType, previousValue, currentValue));

        logger.LogInformation("Watchdog {Kind} for {Host}: {Message}", kind, target.Hostname, message);
    }

    // === Probes ===

    private sealed record ProbeResult(bool Success, string? Value, double? LatencyMs, string? Error);

    private async Task<ProbeResult> ProbeAsync(WatchdogTarget target, CancellationToken ct) => target.CheckType switch
    {
        WatchdogCheckType.Dns => await ResolveDnsAsync(target.Hostname, ct),
        WatchdogCheckType.Ping => await PingAsync(target.Hostname, ct),
        _ => new ProbeResult(false, null, null, "Unsupported check type")
    };

    private static bool NeedsConfirmation(WatchdogTarget target, ProbeResult probe)
    {
        if (target.LastCheckedAt is null) return false;
        if (probe.Success != target.LastSuccess) return true;
        // Ping values differ on every check by nature, so only DNS answers are worth re-confirming.
        return target.CheckType == WatchdogCheckType.Dns && probe.Success && probe.Value != target.LastValue;
    }

    private static async Task<ProbeResult> ResolveDnsAsync(string hostname, CancellationToken ct)
    {
        // A and AAAA are queried separately: a combined AF_UNSPEC lookup fails as a whole when only
        // one of the two underlying queries is lost, which shows up as a phantom record change.
        var v4 = await ResolveFamilyAsync(hostname, AddressFamily.InterNetwork, ct);
        var v6 = await ResolveFamilyAsync(hostname, AddressFamily.InterNetworkV6, ct);

        if (v4.Addresses.Count == 0 && v6.Addresses.Count == 0)
            return new ProbeResult(false, null, null, v4.Error ?? v6.Error ?? "No addresses returned");

        var parts = new List<string>();
        if (v4.Addresses.Count > 0) parts.Add($"A: {string.Join(", ", v4.Addresses)}");
        if (v6.Addresses.Count > 0) parts.Add($"AAAA: {string.Join(", ", v6.Addresses)}");

        return new ProbeResult(true, string.Join(" | ", parts), null, null);
    }

    private static async Task<(List<string> Addresses, string? Error)> ResolveFamilyAsync(
        string hostname, AddressFamily family, CancellationToken ct)
    {
        string? lastError = null;

        for (var attempt = 0; attempt < DnsAttempts; attempt++)
        {
            if (attempt > 0) await Task.Delay(DnsRetryDelay, ct);

            try
            {
                var addresses = await Dns.GetHostAddressesAsync(hostname, family, ct);
                if (addresses.Length > 0)
                {
                    // Ordered so that a reshuffled round-robin answer is not reported as a change.
                    return (addresses.Select(a => a.ToString()).OrderBy(a => a, StringComparer.Ordinal).ToList(), null);
                }

                lastError = "No addresses returned";
            }
            catch (OperationCanceledException)
            {
                throw;
            }
            catch (Exception ex)
            {
                lastError = ex.Message;
            }
        }

        return ([], lastError);
    }

    private static async Task<ProbeResult> PingAsync(string hostname, CancellationToken ct)
    {
        var buffer = new byte[32];
        var replies = new List<double>();
        string? lastError = null;

        using var ping = new Ping();
        for (var i = 0; i < PingSamples; i++)
        {
            ct.ThrowIfCancellationRequested();
            try
            {
                var reply = await ping.SendPingAsync(hostname, PingTimeout, buffer, null, ct);
                if (reply.Status == IPStatus.Success) replies.Add(reply.RoundtripTime);
                else lastError = reply.Status.ToString();
            }
            catch (OperationCanceledException)
            {
                throw;
            }
            catch (Exception ex)
            {
                lastError = ex.InnerException?.Message ?? ex.Message;
            }
        }

        if (replies.Count == 0)
            return new ProbeResult(false, null, null, lastError ?? "No reply");

        var avg = replies.Average();
        return new ProbeResult(true, $"{avg:F1} ms", avg, null);
    }

    private static string? Truncate(string? value, int maxLength) =>
        value is not null && value.Length > maxLength ? value[..maxLength] : value;
}
