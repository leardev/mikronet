using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
[Authorize(Policy = AuthConstants.ViewerPolicy)]
public class FirmwareController(AppDbContext db) : ControllerBase
{
    /// <summary>
    /// Returns known firmware releases and which devices need updates.
    /// </summary>
    [HttpGet]
    public async Task<ActionResult<FirmwareStatusDto>> GetFirmwareStatus()
    {
        var releases = await db.FirmwareReleases
            .OrderByDescending(f => f.CheckedAt)
            .Take(20)
            .ToListAsync();

        var devices = await db.Devices
            .Where(d => d.FirmwareVersion != null &&
                        (d.DeviceType == DeviceType.RouterOsRouter || d.DeviceType == DeviceType.RouterOsSwitch))
            .OrderBy(d => d.DeviceType == DeviceType.RouterOsRouter ? 0 : 1)
            .ThenBy(d => d.Name)
            .Select(d => new FirmwareDeviceDto(d.Id, d.Name, d.FirmwareVersion!, d.Model))
            .ToListAsync();

        var latestStable = releases.FirstOrDefault(r => r.Channel == "stable")?.Version;
        var latestLts = releases.FirstOrDefault(r => r.Channel == "long-term")?.Version;

        var outdated = devices
            .Where(d => {
                var ver = d.CurrentVersion.Split(' ')[0];
                return RouterOsVersion.IsOutdated(ver, latestStable, latestLts);
            })
            .ToList();

        return Ok(new FirmwareStatusDto(
            latestStable, latestLts,
            releases.Select(r => new FirmwareReleaseDto(r.Channel, r.Version, r.ChangelogUrl, r.CheckedAt)).ToList(),
            outdated));
    }
}

public record FirmwareReleaseDto(string Channel, string Version, string? ChangelogUrl, DateTime CheckedAt);
public record FirmwareDeviceDto(Guid DeviceId, string Name, string CurrentVersion, string? Model);
public record FirmwareStatusDto(string? LatestStable, string? LatestLts, List<FirmwareReleaseDto> Releases, List<FirmwareDeviceDto> OutdatedDevices);
