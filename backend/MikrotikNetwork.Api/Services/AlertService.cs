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

    public void Enqueue(AlertEventType eventType, string message, string? targetId = null)
    {
        _eventQueue.Enqueue(new AlertEvent(eventType, message, targetId, DateTime.UtcNow));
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
        await DispatchAsync(channel, $"Test alert from MikroNet at {DateTime.UtcNow:u}", settings, ct);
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
                    await DispatchAsync(rule.Channel, evt.Message, settings, ct);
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

    private async Task DispatchAsync(AlertChannel channel, string message, Dictionary<string, string> settings, CancellationToken ct)
    {
        switch (channel)
        {
            case AlertChannel.Email:
                await SendEmailAsync(message, settings, ct);
                break;
            case AlertChannel.Webhook:
                await SendWebhookAsync(message, settings, ct);
                break;
            case AlertChannel.Telegram:
                await SendTelegramAsync(message, settings, ct);
                break;
        }
    }

    private async Task SendEmailAsync(string message, Dictionary<string, string> settings, CancellationToken ct)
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

        var mailMessage = new System.Net.Mail.MailMessage(from, to, "[MikroNet] Alert", message);
        await smtpClient.SendMailAsync(mailMessage, ct);
    }

    private async Task SendWebhookAsync(string message, Dictionary<string, string> settings, CancellationToken ct)
    {
        var url = settings.GetValueOrDefault("alert.webhook.url") ?? throw new InvalidOperationException("Webhook URL not configured");
        using var client = httpClientFactory.CreateClient();
        var payload = JsonSerializer.Serialize(new { text = message, source = "MikroNet", timestamp = DateTime.UtcNow });
        var content = new StringContent(payload, Encoding.UTF8, "application/json");
        var response = await client.PostAsync(url, content, ct);
        response.EnsureSuccessStatusCode();
    }

    private async Task SendTelegramAsync(string message, Dictionary<string, string> settings, CancellationToken ct)
    {
        var botToken = settings.GetValueOrDefault("alert.telegram.botToken") ?? throw new InvalidOperationException("Telegram bot token not configured");
        var chatId = settings.GetValueOrDefault("alert.telegram.chatId") ?? throw new InvalidOperationException("Telegram chat ID not configured");

        using var client = httpClientFactory.CreateClient();
        var url = $"https://api.telegram.org/bot{botToken}/sendMessage";
        var payload = JsonSerializer.Serialize(new { chat_id = chatId, text = $"🔔 *MikroNet Alert*\n{message}", parse_mode = "Markdown" });
        var content = new StringContent(payload, Encoding.UTF8, "application/json");
        var response = await client.PostAsync(url, content, ct);
        if (!response.IsSuccessStatusCode)
        {
            var body = await response.Content.ReadAsStringAsync(ct);
            throw new InvalidOperationException($"Telegram API error ({(int)response.StatusCode}): {body}");
        }
    }

    private record AlertEvent(AlertEventType EventType, string Message, string? TargetId, DateTime Timestamp);
}
