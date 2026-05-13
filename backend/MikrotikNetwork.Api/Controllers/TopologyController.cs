using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
[Authorize(Policy = AuthConstants.ViewerPolicy)]
public class TopologyController(AppDbContext db) : ControllerBase
{
    /// <summary>
    /// Returns the network topology as a graph of nodes and links discovered via LLDP/CDP.
    /// </summary>
    [HttpGet]
    public async Task<ActionResult<TopologyDto>> GetTopology()
    {
        var devices = await db.Devices
            .Select(d => new TopologyNodeDto(d.Id, d.Name, d.Host, d.DeviceType.ToString(), d.Status.ToString(), d.Model))
            .ToListAsync();

        // Include UniFi devices as nodes
        var unifiDevices = await db.UnifiDevices
            .Select(d => new TopologyNodeDto(
                Guid.Parse($"00000000-0000-0000-0000-{d.Id:x12}"),
                d.Name ?? d.Mac, d.Ip ?? "", d.DeviceType ?? "UniFi", d.Status, d.Model))
            .ToListAsync();

        var links = await db.TopologyLinks
            .Select(l => new TopologyLinkDto(
                l.DeviceId, l.LocalInterface,
                l.RemoteDeviceId, l.RemoteIdentity, l.RemoteIp,
                l.RemoteInterface, l.RemotePlatform, l.LastSeenAt))
            .ToListAsync();

        return Ok(new TopologyDto(devices.Concat(unifiDevices).ToList(), links));
    }
}

public record TopologyNodeDto(Guid Id, string Name, string Host, string DeviceType, string Status, string? Model);
public record TopologyLinkDto(Guid SourceDeviceId, string LocalInterface, Guid? TargetDeviceId, string? RemoteIdentity, string? RemoteIp, string? RemoteInterface, string? RemotePlatform, DateTime LastSeenAt);
public record TopologyDto(List<TopologyNodeDto> Nodes, List<TopologyLinkDto> Links);
