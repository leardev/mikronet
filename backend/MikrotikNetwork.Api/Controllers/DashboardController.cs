using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
public class DashboardController(AppDbContext db) : ControllerBase
{
    [HttpGet]
    public async Task<ActionResult<DashboardDto>> Get()
    {
        var devices = await db.Devices.ToListAsync();
        var totalClients = await db.ArpEntries
            .Select(a => a.MacAddress)
            .Distinct()
            .CountAsync();

        var latestMetrics = await db.DeviceMetrics
            .GroupBy(m => m.DeviceId)
            .Select(g => g.OrderByDescending(m => m.Timestamp).First())
            .ToListAsync();

        var totalTx = latestMetrics.Sum(m => m.TxRate ?? 0);
        var totalRx = latestMetrics.Sum(m => m.RxRate ?? 0);

        var alertCount = devices.Count(d => d.Status == Models.DeviceStatus.Error || d.Status == Models.DeviceStatus.Offline);

        var router = devices.FirstOrDefault(d => d.DeviceType == Models.DeviceType.RouterOsRouter);
        WanInfoDto? wanInfo = null;
        if (router is not null)
        {
            var wan = await db.WanInfos.FirstOrDefaultAsync(w => w.DeviceId == router.Id);
            if (wan is not null)
            {
                wanInfo = new WanInfoDto(wan.IpAddress, wan.Gateway, wan.Dns1, wan.Dns2, wan.IspName, wan.Interface, wan.UptimeSeconds);
            }
        }

        var deviceDtos = devices.Select(d => new DeviceDto(
            d.Id, d.Name, d.Host, d.Port, d.Username,
            d.DeviceType.ToString(), d.Status.ToString(),
            d.Model, d.FirmwareVersion, d.MacAddress, d.SerialNumber,
            d.CpuUsage, d.MemoryUsed, d.MemoryTotal, d.UptimeSeconds,
            d.CreatedAt, d.LastSeenAt,
            "Mikrotik"
        )).ToList();

        return Ok(new DashboardDto(
            devices.Count,
            devices.Count(d => d.Status == Models.DeviceStatus.Online),
            totalClients,
            totalTx,
            totalRx,
            alertCount,
            wanInfo,
            deviceDtos
        ));
    }
}
