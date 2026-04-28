using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
public class DevicesController(AppDbContext db) : ControllerBase
{
    [HttpGet]
    public async Task<ActionResult<IReadOnlyList<DeviceDto>>> GetAll()
    {
        var mikrotikDevices = await db.Devices
            .OrderBy(d => d.Name)
            .Select(d => ToDto(d))
            .ToListAsync();

        var unifiEntities = await db.UnifiDevices
            .OrderBy(d => d.Name)
            .ToListAsync();

        var unifiDevices = unifiEntities.Select(d => new DeviceDto(
            ToUnifiGuid(d.Id),
            d.Name ?? d.Mac,
            d.Ip ?? "",
            0,
            "",
            d.DeviceType != null ? $"UniFi {d.DeviceType}" : "UniFi",
            MapUnifiState(d.Status),
            d.Model,
            d.FirmwareVersion,
            d.Mac,
            null,
            null, null, null,
            d.UptimeSeconds,
            d.LastSeenAt,
            d.LastSeenAt,
            "UniFi"
        ));

        var all = mikrotikDevices.Concat(unifiDevices).ToList();
        return Ok(all);
    }

    [HttpGet("{id:guid}")]
    public async Task<ActionResult<DeviceDto>> GetById(Guid id)
    {
        var device = await db.Devices.FindAsync(id);
        if (device is null) return NotFound();
        return Ok(ToDto(device));
    }

    [HttpPost]
    public async Task<ActionResult<DeviceDto>> Create([FromBody] DeviceCreateDto dto)
    {
        if (!Enum.TryParse<DeviceType>(dto.DeviceType, true, out var deviceType))
            return BadRequest(new { error = $"Invalid device type: {dto.DeviceType}" });

        // TODO: Replace with proper encryption (Data Protection API) before production
        var device = new Device
        {
            Id = Guid.NewGuid(),
            Name = dto.Name,
            Host = dto.Host,
            Port = dto.Port,
            Username = dto.Username,
            EncryptedPassword = Convert.ToBase64String(System.Text.Encoding.UTF8.GetBytes(dto.Password)),
            DeviceType = deviceType,
            Status = DeviceStatus.Pending,
            CreatedAt = DateTime.UtcNow
        };

        db.Devices.Add(device);
        await db.SaveChangesAsync();

        return CreatedAtAction(nameof(GetById), new { id = device.Id }, ToDto(device));
    }

    [HttpPut("{id:guid}")]
    public async Task<ActionResult<DeviceDto>> Update(Guid id, [FromBody] DeviceUpdateDto dto)
    {
        var device = await db.Devices.FindAsync(id);
        if (device is null) return NotFound();

        if (dto.Name is not null) device.Name = dto.Name;
        if (dto.Host is not null) device.Host = dto.Host;
        if (dto.Port is not null) device.Port = dto.Port.Value;
        if (dto.Username is not null) device.Username = dto.Username;
        if (dto.Password is not null)
            device.EncryptedPassword = Convert.ToBase64String(
                System.Text.Encoding.UTF8.GetBytes(dto.Password));
        // These are always set (null means clear the override)
        device.LanInterfaceList = string.IsNullOrWhiteSpace(dto.LanInterfaceList) ? null : dto.LanInterfaceList.Trim();
        device.WanInterfaceList = string.IsNullOrWhiteSpace(dto.WanInterfaceList) ? null : dto.WanInterfaceList.Trim();

        await db.SaveChangesAsync();
        return Ok(ToDto(device));
    }

    [HttpDelete("{id:guid}")]
    public async Task<IActionResult> Delete(Guid id)
    {
        var device = await db.Devices.FindAsync(id);
        if (device is null) return NotFound();

        db.Devices.Remove(device);
        await db.SaveChangesAsync();
        return NoContent();
    }

    private static DeviceDto ToDto(Device d) => new(
        d.Id, d.Name, d.Host, d.Port, d.Username,
        d.DeviceType.ToString(), d.Status.ToString(),
        d.Model, d.FirmwareVersion, d.MacAddress, d.SerialNumber,
        d.CpuUsage, d.MemoryUsed, d.MemoryTotal, d.UptimeSeconds,
        d.CreatedAt, d.LastSeenAt,
        d.LanInterfaceList, d.WanInterfaceList,
        "Mikrotik"
    );

    /// <summary>Deterministic GUID from a UniFi device long id.</summary>
    private static Guid ToUnifiGuid(long id)
    {
        var bytes = new byte[16];
        // Mark as UniFi namespace: first 4 bytes = 0xUNIF
        bytes[0] = 0xAA;
        BitConverter.TryWriteBytes(bytes.AsSpan(8), id);
        return new Guid(bytes);
    }

    /// <summary>Map UniFi API state enum to display status.</summary>
    private static string MapUnifiState(string state) => state.ToUpperInvariant() switch
    {
        "ONLINE" => "Online",
        "OFFLINE" => "Offline",
        "UPDATING" => "Updating",
        "PENDING_ADOPTION" or "ADOPTING" => "Pending",
        _ => state
    };
}
