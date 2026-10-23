using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.AspNetCore.SignalR;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
[Authorize(Policy = AuthConstants.AdminPolicy)]
public class SettingsController(AppDbContext db, IHubContext<NetworkHub> hub) : ControllerBase
{
    [HttpGet]
    public async Task<ActionResult<AppSettingsDto>> GetSettings()
    {
        var settings = await db.AppSettings.ToDictionaryAsync(s => s.Key, s => s.Value);
        return Ok(BuildDto(settings));
    }

    [HttpPut]
    public async Task<ActionResult<AppSettingsDto>> UpdateSettings(AppSettingsUpdateDto dto)
    {
        if (dto.DnsEnrichment.HasValue)
            await UpsertAsync("traffic.dnsEnrichment", dto.DnsEnrichment.Value ? "true" : "false");
        if (dto.RetentionDeviceMetricsDays.HasValue)
            await UpsertAsync("retention.deviceMetrics.days", ClampDays(dto.RetentionDeviceMetricsDays.Value));
        if (dto.RetentionLatencyDays.HasValue)
            await UpsertAsync("retention.latency.days", ClampDays(dto.RetentionLatencyDays.Value));
        if (dto.RetentionTrafficDays.HasValue)
            await UpsertAsync("retention.traffic.days", ClampDays(dto.RetentionTrafficDays.Value));
        if (dto.RetentionGeoTrafficDays.HasValue)
            await UpsertAsync("retention.geoTraffic.days", ClampDays(dto.RetentionGeoTrafficDays.Value));
        if (dto.RetentionArpEntriesDays.HasValue)
            await UpsertAsync("retention.arpEntries.days", ClampDays(dto.RetentionArpEntriesDays.Value));
        if (dto.RetentionClientSessionsDays.HasValue)
            await UpsertAsync("retention.clientSessions.days", ClampDays(dto.RetentionClientSessionsDays.Value));
        if (dto.RetentionDnsQueriesDays.HasValue)
            await UpsertAsync("retention.dnsQueries.days", ClampDays(dto.RetentionDnsQueriesDays.Value));
        if (dto.RetentionLogsDays.HasValue)
            await UpsertAsync("retention.logs.days", ClampDays(dto.RetentionLogsDays.Value));
        if (dto.RetentionIconCacheDays.HasValue)
            await UpsertAsync("retention.iconCache.days", ClampDays(dto.RetentionIconCacheDays.Value));
        if (dto.RetentionIdsDays.HasValue)
            await UpsertAsync("retention.ids.days", ClampDays(dto.RetentionIdsDays.Value));

        await AuditHelper.LogAsync(db, hub, HttpContext, "Update", "Settings", null, "Updated application settings");
        await db.SaveChangesAsync();
        var settings = await db.AppSettings.ToDictionaryAsync(s => s.Key, s => s.Value);
        return Ok(BuildDto(settings));
    }

    public const string InstanceNameKey = "app.instanceName";
    public const string DefaultInstanceName = "MikroNet";
    private const int MaxInstanceNameLength = 60;

    /// <summary>Name of this installation (sidebar, browser tab, login screen). Public: the login screen shows it before sign-in.</summary>
    [HttpGet("branding")]
    [AllowAnonymous]
    public async Task<ActionResult<BrandingDto>> GetBranding()
    {
        var name = await db.AppSettings.AsNoTracking().Where(s => s.Key == InstanceNameKey).Select(s => s.Value).FirstOrDefaultAsync();
        return Ok(new BrandingDto(string.IsNullOrWhiteSpace(name) ? DefaultInstanceName : name));
    }

    /// <summary>Renames this installation; an empty name restores the default.</summary>
    [HttpPut("branding")]
    public async Task<ActionResult<BrandingDto>> UpdateBranding([FromBody] BrandingDto dto)
    {
        var name = dto.InstanceName?.Trim() ?? "";
        if (name.Length > MaxInstanceNameLength)
            return BadRequest(new { error = $"The name can be at most {MaxInstanceNameLength} characters" });
        if (name.Any(char.IsControl))
            return BadRequest(new { error = "The name cannot contain control characters" });

        var existing = await db.AppSettings.FindAsync(InstanceNameKey);
        if (name.Length == 0 || name == DefaultInstanceName)
        {
            if (existing != null) db.AppSettings.Remove(existing);
        }
        else await UpsertAsync(InstanceNameKey, name);

        await AuditHelper.LogAsync(db, hub, HttpContext, "Update", "Settings", null, $"Renamed instance to '{(name.Length == 0 ? DefaultInstanceName : name)}'");
        await db.SaveChangesAsync();
        return Ok(new BrandingDto(name.Length == 0 ? DefaultInstanceName : name));
    }

    [HttpPost("purge")]
    public async Task<ActionResult<DataPurgeResultDto>> PurgeNow()
    {
        var settings = await db.AppSettings.ToDictionaryAsync(s => s.Key, s => s.Value);
        static int ParseDays(Dictionary<string, string> s, string key, int def) => int.TryParse(s.GetValueOrDefault(key), out var v) ? v : def;

        var now = DateTime.UtcNow;
        var metricsCutoff = now.AddDays(-ParseDays(settings, "retention.deviceMetrics.days", 30));
        var latencyCutoff = now.AddDays(-ParseDays(settings, "retention.latency.days", 30));
        var trafficCutoff = now.AddDays(-ParseDays(settings, "retention.traffic.days", 30));
        var geoCutoff = now.AddDays(-ParseDays(settings, "retention.geoTraffic.days", 90));
        var arpCutoff = now.AddDays(-ParseDays(settings, "retention.arpEntries.days", 7));
        var sessionsCutoff = now.AddDays(-ParseDays(settings, "retention.clientSessions.days", 30));
        var dnsCutoff = now.AddDays(-ParseDays(settings, "retention.dnsQueries.days", 30));
        var idsCutoff = now.AddDays(-ParseDays(settings, "retention.ids.days", 90));

        var m = await db.DeviceMetrics.Where(x => x.Timestamp < metricsCutoff).ExecuteDeleteAsync();
        var l = await db.LatencyMeasurements.Where(x => x.Timestamp < latencyCutoff).ExecuteDeleteAsync();
        var t = await db.TrafficEntries.Where(x => x.Timestamp < trafficCutoff).ExecuteDeleteAsync();
        var g = await db.GeoTrafficSummaries.Where(x => x.BucketTime < geoCutoff).ExecuteDeleteAsync();
        var a = await db.ArpEntries.Where(x => x.LastSeenAt < arpCutoff).ExecuteDeleteAsync();
        var cs = await db.ClientSessions.Where(x => x.ConnectedAt < sessionsCutoff).ExecuteDeleteAsync();
        var d = await db.DnsQueries.Where(x => x.Timestamp < dnsCutoff).ExecuteDeleteAsync();
        // Same rule as the hourly job: open incidents stay, however old
        var ids = await db.IdsIncidents.Where(x => x.LastSeenAt < idsCutoff && x.ResolvedAt != null).ExecuteDeleteAsync();

        await AuditHelper.LogAsync(db, hub, HttpContext, "Purge", "Data", null, $"Purged expired data: {m+l+t+g+a+cs+d+ids} rows");
        await db.SaveChangesAsync();
        return Ok(new DataPurgeResultDto(m, l, t, g, a, cs, d, ids));
    }

    [HttpPost("purge/all")]
    public async Task<ActionResult<DataPurgeResultDto>> PurgeAll()
    {
        var m = await db.DeviceMetrics.ExecuteDeleteAsync();
        var l = await db.LatencyMeasurements.ExecuteDeleteAsync();
        var t = await db.TrafficEntries.ExecuteDeleteAsync();
        var g = await db.GeoTrafficSummaries.ExecuteDeleteAsync();
        var a = await db.ArpEntries.ExecuteDeleteAsync();
        var cs = await db.ClientSessions.ExecuteDeleteAsync();
        var d = await db.DnsQueries.ExecuteDeleteAsync();

        await AuditHelper.LogAsync(db, hub, HttpContext, "PurgeAll", "Data", null, $"Purged all data: {m+l+t+g+a+cs+d} rows");
        await db.SaveChangesAsync();
        return Ok(new DataPurgeResultDto(m, l, t, g, a, cs, d));
    }

    private static AppSettingsDto BuildDto(Dictionary<string, string> settings)
    {
        int GetDays(string key, int def) => int.TryParse(settings.GetValueOrDefault(key), out var v) ? v : def;
        return new AppSettingsDto(
            DnsEnrichment: settings.GetValueOrDefault("traffic.dnsEnrichment", "true") == "true",
            RetentionDeviceMetricsDays: GetDays("retention.deviceMetrics.days", 30),
            RetentionLatencyDays: GetDays("retention.latency.days", 30),
            RetentionTrafficDays: GetDays("retention.traffic.days", 30),
            RetentionGeoTrafficDays: GetDays("retention.geoTraffic.days", 90),
            RetentionArpEntriesDays: GetDays("retention.arpEntries.days", 7),
            RetentionClientSessionsDays: GetDays("retention.clientSessions.days", 30),
            RetentionDnsQueriesDays: GetDays("retention.dnsQueries.days", 30),
            RetentionLogsDays: GetDays("retention.logs.days", 30),
            RetentionIconCacheDays: GetDays("retention.iconCache.days", 30),
            RetentionIdsDays: GetDays("retention.ids.days", 90)
        );
    }

    private static string ClampDays(int days) => Math.Clamp(days, 1, 3650).ToString();

    private async Task UpsertAsync(string key, string value)
    {
        var existing = await db.AppSettings.FindAsync(key);
        if (existing != null)
            existing.Value = value;
        else
            db.AppSettings.Add(new AppSetting { Key = key, Value = value });
    }
}
