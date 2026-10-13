using System.Text.Json;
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
[Authorize(Policy = AuthConstants.ViewerPolicy)]
public class ReportsController(AppDbContext db, IHubContext<NetworkHub> hub) : ControllerBase
{
    [HttpGet]
    public async Task<ActionResult<List<NetworkReportSummaryDto>>> GetReports([FromQuery] Guid? deviceId, [FromQuery] int limit = 20)
    {
        var query = db.NetworkReports.Include(r => r.Device).Where(r => r.DeviceId == deviceId);
        var reports = await query
            .OrderByDescending(r => r.PeriodEnd)
            .Take(Math.Clamp(limit, 1, 100))
            .ToListAsync();

        return Ok(reports.Select(ToSummaryDto).ToList());
    }

    [HttpGet("{id:guid}")]
    public async Task<ActionResult<NetworkReportDetailDto>> GetReport(Guid id)
    {
        var report = await db.NetworkReports.Include(r => r.Device).FirstOrDefaultAsync(r => r.Id == id);
        if (report is null) return NotFound();
        return Ok(ToDetailDto(report));
    }

    [HttpGet("latest")]
    public async Task<ActionResult<NetworkReportDetailDto>> GetLatest([FromQuery] Guid? deviceId)
    {
        var report = await db.NetworkReports.Include(r => r.Device)
            .Where(r => r.DeviceId == deviceId)
            .OrderByDescending(r => r.PeriodEnd)
            .FirstOrDefaultAsync();
        if (report is null) return NotFound();
        return Ok(ToDetailDto(report));
    }

    [HttpPost("generate")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<ActionResult<NetworkReportDetailDto>> GenerateNow([FromServices] NetworkReportService reportService)
    {
        var id = await reportService.GenerateNowAsync(HttpContext.RequestAborted);
        var report = await db.NetworkReports.Include(r => r.Device).FirstOrDefaultAsync(r => r.Id == id);
        return report is null ? NotFound() : Ok(ToDetailDto(report));
    }

    /// <summary>
    /// Deletes a report. Deleting a network-wide report also removes the per-device reports
    /// generated for the same period, since they were produced together and are never shown alone.
    /// </summary>
    [HttpDelete("{id:guid}")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<IActionResult> DeleteReport(Guid id)
    {
        var report = await db.NetworkReports.FindAsync(id);
        if (report is null) return NotFound();

        var batch = report.DeviceId is null
            ? await db.NetworkReports
                .Where(r => r.PeriodStart == report.PeriodStart && r.PeriodEnd == report.PeriodEnd)
                .ToListAsync()
            : [report];
        db.NetworkReports.RemoveRange(batch);
        await AuditHelper.LogAsync(db, hub, HttpContext, "Delete", "NetworkReport", id.ToString(),
            $"Deleted report {report.PeriodStart:yyyy-MM-dd HH:mm} – {report.PeriodEnd:yyyy-MM-dd HH:mm} ({batch.Count} incl. per-device)");
        await db.SaveChangesAsync();
        return NoContent();
    }

    [HttpGet("settings")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<ActionResult<ReportSettingsDto>> GetSettings()
    {
        var settings = await db.AppSettings.Where(s => s.Key.StartsWith("reports.")).ToDictionaryAsync(s => s.Key, s => s.Value);
        return Ok(new ReportSettingsDto(
            settings.GetValueOrDefault("reports.enabled") == "true",
            settings.GetValueOrDefault("reports.email.to")));
    }

    [HttpPut("settings")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<ActionResult<ReportSettingsDto>> UpdateSettings([FromBody] ReportSettingsUpdateDto dto)
    {
        if (dto.Enabled.HasValue)
            await UpsertAsync("reports.enabled", dto.Enabled.Value ? "true" : "false");
        if (dto.EmailTo is not null)
            await UpsertAsync("reports.email.to", dto.EmailTo);

        await db.SaveChangesAsync();
        var settings = await db.AppSettings.Where(s => s.Key.StartsWith("reports.")).ToDictionaryAsync(s => s.Key, s => s.Value);
        return Ok(new ReportSettingsDto(
            settings.GetValueOrDefault("reports.enabled") == "true",
            settings.GetValueOrDefault("reports.email.to")));
    }

    private async Task UpsertAsync(string key, string value)
    {
        var existing = await db.AppSettings.FindAsync(key);
        if (existing is not null)
            existing.Value = value;
        else
            db.AppSettings.Add(new AppSetting { Key = key, Value = value });
    }

    private static NetworkReportSummaryDto ToSummaryDto(NetworkReport r)
    {
        var data = JsonSerializer.Deserialize<NetworkReportDataDto>(r.DataJson);
        return new NetworkReportSummaryDto(
            r.Id, r.DeviceId, r.Device?.Name, r.PeriodStart, r.PeriodEnd, r.GeneratedAt, r.Emailed,
            data?.TotalTxBytes ?? 0, data?.TotalRxBytes ?? 0, data?.UptimePercent, r.IsManual);
    }

    private static NetworkReportDetailDto ToDetailDto(NetworkReport r)
    {
        var data = JsonSerializer.Deserialize<NetworkReportDataDto>(r.DataJson)
            ?? new NetworkReportDataDto([], 0, 0, null, 0, 0, [], [], [], [], null, null, null);
        return new NetworkReportDetailDto(r.Id, r.DeviceId, r.Device?.Name, r.PeriodStart, r.PeriodEnd, r.GeneratedAt, r.Emailed, data);
    }
}
