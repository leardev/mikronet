using System.Collections.Concurrent;
using System.Net.Http.Headers;
using System.Text;
using System.Text.Json;
using Microsoft.AspNetCore.SignalR;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Processes alert events, evaluates rules, and dispatches notifications
/// via email (SMTP), webhook, and Telegram.
/// </summary>
public class AlertService(
    IServiceScopeFactory scopeFactory,
    IHttpClientFactory httpClientFactory,
    IHubContext<NetworkHub> hub,
    ILogger<AlertService> logger) : BackgroundService
{
    private readonly ConcurrentQueue<AlertEvent> _eventQueue = new();
    private readonly ConcurrentDictionary<string, DateTime> _cooldowns = new();

    /// <param name="level">Graded events (IDS severity 1-3) are only dispatched to rules whose Threshold is at most this level.</param>
    public void Enqueue(AlertEventType eventType, string message, string? targetId = null, string? details = null, string? title = null, double? level = null)
    {
        _eventQueue.Enqueue(new AlertEvent(eventType, message, targetId, DateTime.UtcNow, details, title, level));
    }

    /// <summary>
    /// Immediately dispatches a test message on the given channel using the current
    /// settings, bypassing the alert-rule queue so failures surface directly to the caller.
    /// </summary>
    public async Task SendTestAsync(AlertChannel channel, CancellationToken ct = default)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
        var settings = await db.AppSettings.Where(s => s.Key.StartsWith("alert.")).ToDictionaryAsync(s => s.Key, s => s.Value, ct);
        var testEvent = new AlertEvent(AlertEventType.DeviceOnline, $"Test alert from MikroNet at {DateTime.UtcNow:u}", null, DateTime.UtcNow, Title: "Test Alert");
        await DispatchAsync(channel, testEvent, settings, ct);
    }

    protected override async Task ExecuteAsync(CancellationToken stoppingToken)
    {
        while (!stoppingToken.IsCancellationRequested)
        {
            try
            {
                await ProcessQueueAsync(stoppingToken);
            }
            catch (Exception ex) when (ex is not OperationCanceledException)
            {
                logger.LogError(ex, "Error processing alert queue");
            }

            await Task.Delay(TimeSpan.FromSeconds(2), stoppingToken);
        }
    }

    private async Task ProcessQueueAsync(CancellationToken ct)
    {
        var events = new List<AlertEvent>();
        while (_eventQueue.TryDequeue(out var evt))
            events.Add(evt);

        if (events.Count == 0) return;

        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
        var rules = await db.AlertRules.Where(r => r.Enabled).ToListAsync(ct);
        var settings = await db.AppSettings.Where(s => s.Key.StartsWith("alert.")).ToDictionaryAsync(s => s.Key, s => s.Value, ct);

        foreach (var evt in events)
        {
            var matchingRules = rules.Where(r => r.EventType == evt.EventType).ToList();

            foreach (var rule in matchingRules)
            {
                if (evt.Level is double level && rule.Threshold is double minLevel && level < minLevel)
                    continue;

                // Check cooldown
                var cooldownKey = $"{rule.Id}:{evt.TargetId ?? "global"}";
                if (_cooldowns.TryGetValue(cooldownKey, out var lastFired) &&
                    DateTime.UtcNow - lastFired < TimeSpan.FromMinutes(rule.CooldownMinutes))
                    continue;

                var notification = new AlertNotification
                {
                    AlertRuleId = rule.Id,
                    EventType = evt.EventType,
                    Channel = rule.Channel,
                    Message = evt.Message,
                    CreatedAt = DateTime.UtcNow
                };

                try
                {
                    await DispatchAsync(rule.Channel, evt, settings, ct);
                    notification.Delivered = true;
                    _cooldowns[cooldownKey] = DateTime.UtcNow;
                }
                catch (Exception ex)
                {
                    notification.Error = ex.Message.Length > 500 ? ex.Message[..500] : ex.Message;
                    logger.LogWarning(ex, "Failed to deliver alert via {Channel}", rule.Channel);
                }

                db.AlertNotifications.Add(notification);

                // Push real-time notification via SignalR
                await hub.AlertTriggered(evt.EventType.ToString(), evt.Message);
            }
        }

        await db.SaveChangesAsync(ct);
    }

    private async Task DispatchAsync(AlertChannel channel, AlertEvent evt, Dictionary<string, string> settings, CancellationToken ct)
    {
        switch (channel)
        {
            case AlertChannel.Email:
                await SendEmailAsync(evt, settings, ct);
                break;
            case AlertChannel.Webhook:
                await SendWebhookAsync(evt, settings, ct);
                break;
            case AlertChannel.Telegram:
                await SendTelegramAsync(evt, settings, ct);
                break;
        }
    }

    private async Task SendEmailAsync(AlertEvent evt, Dictionary<string, string> settings, CancellationToken ct)
    {
        var host = settings.GetValueOrDefault("alert.smtp.host") ?? throw new InvalidOperationException("SMTP host not configured");
        var portStr = settings.GetValueOrDefault("alert.smtp.port", "587");
        var username = settings.GetValueOrDefault("alert.smtp.username", "");
        var password = settings.GetValueOrDefault("alert.smtp.password", "");
        var from = settings.GetValueOrDefault("alert.smtp.from") ?? throw new InvalidOperationException("SMTP from address not configured");
        var to = settings.GetValueOrDefault("alert.email.to") ?? throw new InvalidOperationException("Email recipient not configured");
        var useSsl = settings.GetValueOrDefault("alert.smtp.ssl", "true") == "true";

        using var smtpClient = new System.Net.Mail.SmtpClient(host, int.Parse(portStr))
        {
            EnableSsl = useSsl,
            Credentials = string.IsNullOrEmpty(username) ? null : new System.Net.NetworkCredential(username, password)
        };

        var mailMessage = new System.Net.Mail.MailMessage(from, to, $"[MikroNet] {evt.DisplayTitle}", BuildPlainBody(evt));
        await smtpClient.SendMailAsync(mailMessage, ct);
    }

    private async Task SendWebhookAsync(AlertEvent evt, Dictionary<string, string> settings, CancellationToken ct)
    {
        var url = settings.GetValueOrDefault("alert.webhook.url") ?? throw new InvalidOperationException("Webhook URL not configured");
        using var client = httpClientFactory.CreateClient();
        var payload = JsonSerializer.Serialize(new
        {
            text = BuildPlainBody(evt),
            title = evt.DisplayTitle,
            eventType = evt.EventType.ToString(),
            message = evt.Message,
            details = evt.Details,
            source = "MikroNet",
            timestamp = DateTime.UtcNow
        });
        var content = new StringContent(payload, Encoding.UTF8, "application/json");
        var response = await client.PostAsync(url, content, ct);
        response.EnsureSuccessStatusCode();
    }

    private async Task SendTelegramAsync(AlertEvent evt, Dictionary<string, string> settings, CancellationToken ct)
    {
        var botToken = settings.GetValueOrDefault("alert.telegram.botToken") ?? throw new InvalidOperationException("Telegram bot token not configured");
        var chatId = settings.GetValueOrDefault("alert.telegram.chatId") ?? throw new InvalidOperationException("Telegram chat ID not configured");

        // HTML rather than Markdown: hostnames and messages routinely contain _ * [ ] which would
        // break Markdown parsing, while HTML only needs & < > escaped.
        var text = new StringBuilder()
            .Append(EmojiFor(evt.EventType)).Append(" <b>").Append(HtmlEscape(evt.DisplayTitle)).Append("</b>\n")
            .Append(HtmlEscape(evt.Message));

        if (!string.IsNullOrWhiteSpace(evt.Details))
            text.Append("\n<pre>").Append(HtmlEscape(evt.Details)).Append("</pre>");

        using var client = httpClientFactory.CreateClient();
        var url = $"https://api.telegram.org/bot{botToken}/sendMessage";
        var payload = JsonSerializer.Serialize(new { chat_id = chatId, text = text.ToString(), parse_mode = "HTML" });
        var content = new StringContent(payload, Encoding.UTF8, "application/json");
        var response = await client.PostAsync(url, content, ct);
        if (!response.IsSuccessStatusCode)
        {
            var body = await response.Content.ReadAsStringAsync(ct);
            throw new InvalidOperationException($"Telegram API error ({(int)response.StatusCode}): {body}");
        }
    }

    private static string BuildPlainBody(AlertEvent evt) =>
        string.IsNullOrWhiteSpace(evt.Details) ? evt.Message : $"{evt.Message}\n\n{evt.Details}";

    private static string HtmlEscape(string value) =>
        value.Replace("&", "&amp;").Replace("<", "&lt;").Replace(">", "&gt;");

    /// <summary>Turns an enum name such as WatchdogDnsChanged into "Watchdog DNS Changed".</summary>
    public static string Humanize(AlertEventType eventType)
    {
        var spaced = System.Text.RegularExpressions.Regex.Replace(eventType.ToString(), "(?<=[a-z])(?=[A-Z])", " ");
        return spaced.Replace("Dns", "DNS").Replace("Cpu", "CPU").Replace("Ids ", "IDS ");
    }

    private static string EmojiFor(AlertEventType eventType) => eventType switch
    {
        AlertEventType.DeviceOffline => "🔴",
        AlertEventType.DeviceOnline => "🟢",
        AlertEventType.HighCpu => "🔥",
        AlertEventType.HighMemory => "🧠",
        AlertEventType.HighLatency => "🐢",
        AlertEventType.LatencyTimeout => "⏱",
        AlertEventType.NewClient => "📱",
        AlertEventType.FirmwareAvailable => "⬆️",
        AlertEventType.WatchdogDnsChanged => "🌐",
        AlertEventType.WatchdogLatencyChanged => "📈",
        AlertEventType.WatchdogUnreachable => "🚫",
        AlertEventType.WatchdogRecovered => "✅",
        AlertEventType.IdsIncident => "🛡",
        _ => "🔔"
    };

    private record AlertEvent(AlertEventType EventType, string Message, string? TargetId, DateTime Timestamp, string? Details = null, string? Title = null, double? Level = null)
    {
        public string DisplayTitle => Title ?? Humanize(EventType);
    }
}
