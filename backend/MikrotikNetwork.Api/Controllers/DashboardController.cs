using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
[Authorize(Policy = AuthConstants.ViewerPolicy)]
public class DashboardController(AppDbContext db) : ControllerBase
{
    [HttpGet]
    public async Task<ActionResult<DashboardDto>> Get()
    {
        var devices = await db.Devices.ToListAsync();

        // Throughput from unified Client table (live rates updated by polling)
        var totalTx = await db.Clients.SumAsync(c => c.TxRate);
        var totalRx = await db.Clients.SumAsync(c => c.RxRate);
        var clientCount = await db.Clients.CountAsync();

        var alertCount = devices.Count(d => d.Status == Models.DeviceStatus.Error || d.Status == Models.DeviceStatus.Offline);

        var router = devices.FirstOrDefault(d => d.DeviceType == Models.DeviceType.RouterOsRouter);
        WanInfoDto? wanInfo = null;
        if (router is not null)
        {
            var wan = await db.WanInfos.FirstOrDefaultAsync(w => w.DeviceId == router.Id);
            if (wan is not null)
            {
                wanInfo = new WanInfoDto(wan.IpAddress, wan.Gateway, wan.Dns1, wan.Dns2, wan.Dns3, wan.Dns4, wan.IspName, wan.Interface, wan.UptimeSeconds, wan.PublicIpv4, wan.PublicIpv6, wan.Ipv6Address, wan.Ipv6Gateway);
            }
        }

        var deviceDtos = devices
            .OrderBy(d => DeviceTypeOrder(d.DeviceType))
            .ThenBy(d => d.Name)
            .Select(d => new DeviceDto(
            d.Id, d.Name, d.Host, d.Port, d.Username,
            d.DeviceType.ToString(), d.Status.ToString(),
            d.Model, d.FirmwareVersion, d.MacAddress, d.SerialNumber,
            d.CpuUsage, d.MemoryUsed, d.MemoryTotal, d.UptimeSeconds,
            d.CreatedAt, d.LastSeenAt,
            d.LanInterfaceList, d.WanInterfaceList,
            d.PollingIntervalSeconds,
            d.DeviceType.ToSourceLabel()
        )).ToList();

        // Include UniFi devices
        var unifiDevices = await db.UnifiDevices.ToListAsync();
        var unifiDeviceDtos = unifiDevices.Select(d => new DeviceDto(
            Guid.Empty, d.Name ?? "Unknown", d.Ip ?? "—", 0, "",
            d.DeviceType != null ? $"UniFi {d.DeviceType}" : "UniFi", Models.DeviceTypeExtensions.MapUnifiState(d.Status),
            d.Model, d.FirmwareVersion, d.Mac, null,
            null, null, null, d.UptimeSeconds,
            d.LastSeenAt, d.LastSeenAt,
            null, null,
            0,
            "UniFi"
        )).ToList();

        var allDevices = deviceDtos.Concat(unifiDeviceDtos.OrderBy(d => d.Name)).ToList();
        var onlineMikrotik = devices.Count(d => d.Status == Models.DeviceStatus.Online);
        var onlineUnifi = unifiDevices.Count(d => string.Equals(d.Status, "Online", StringComparison.OrdinalIgnoreCase));

        // Latency: latest measurement per enabled monitored host
        var latencyData = await db.MonitoredHosts
            .Where(h => h.Enabled)
            .OrderBy(h => h.SortOrder)
            .Select(h => new DashboardLatencyDto(
                h.Id,
                h.Label,
                h.Host,
                db.LatencyMeasurements
                    .Where(m => m.MonitoredHostId == h.Id)
                    .OrderByDescending(m => m.Timestamp)
                    .Select(m => (double?)m.LatencyMs)
                    .FirstOrDefault()
            ))
            .ToListAsync();

        return Ok(new DashboardDto(
            allDevices.Count,
            onlineMikrotik + onlineUnifi,
            clientCount,
            totalTx,
            totalRx,
            alertCount,
            wanInfo,
            allDevices,
            latencyData
        ));
    }

    private static int DeviceTypeOrder(Models.DeviceType dt) => dt switch
    {
        Models.DeviceType.RouterOsRouter => 0,
        Models.DeviceType.RouterOsSwitch => 1,
        Models.DeviceType.SwitchOsSwitch => 2,
        _ => 3,
    };
}
