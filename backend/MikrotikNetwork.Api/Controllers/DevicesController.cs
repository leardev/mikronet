using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.AspNetCore.SignalR;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;
using MikrotikNetwork.Api.Services.Polling;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
[Authorize(Policy = AuthConstants.ViewerPolicy)]
public class DevicesController(AppDbContext db, CredentialProtectionService credentials, IHubContext<NetworkHub> hub, IEnumerable<IDevicePoller> pollers) : ControllerBase
{
    [HttpGet]
    public async Task<ActionResult<IReadOnlyList<DeviceDto>>> GetAll()
    {
        var mikrotikDevices = await db.Devices
            .OrderBy(d => d.DeviceType == Models.DeviceType.RouterOsRouter ? 0
                       : d.DeviceType == Models.DeviceType.RouterOsSwitch ? 1
                       : d.DeviceType == Models.DeviceType.SwitchOsSwitch ? 2
                       : 3)
            .ThenBy(d => d.Name)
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
            Models.DeviceTypeExtensions.MapUnifiState(d.Status),
            d.Model,
            d.FirmwareVersion,
            d.Mac,
            null,
            null, null, null,
            d.UptimeSeconds,
            d.LastSeenAt,
            d.LastSeenAt,
            null, null,
            0,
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

        var device = new Device
        {
            Id = Guid.NewGuid(),
            Name = dto.Name,
            Host = dto.Host,
            Port = dto.Port,
            Username = dto.Username,
            EncryptedPassword = credentials.Protect(dto.Password),
            DeviceType = deviceType,
            Status = DeviceStatus.Pending,
            PollingIntervalSeconds = dto.PollingIntervalSeconds is > 0 ? dto.PollingIntervalSeconds.Value : 5,
            CreatedAt = DateTime.UtcNow
        };

        db.Devices.Add(device);
        await AuditHelper.LogAsync(db, hub, HttpContext, "Create", "Device", device.Id.ToString(), $"Created device '{device.Name}' ({device.DeviceType})");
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
            device.EncryptedPassword = credentials.Protect(dto.Password);
        // These are always set (null means clear the override)
        device.LanInterfaceList = string.IsNullOrWhiteSpace(dto.LanInterfaceList) ? null : dto.LanInterfaceList.Trim();
        device.WanInterfaceList = string.IsNullOrWhiteSpace(dto.WanInterfaceList) ? null : dto.WanInterfaceList.Trim();
        if (dto.PollingIntervalSeconds is > 0)
            device.PollingIntervalSeconds = dto.PollingIntervalSeconds.Value;

        await AuditHelper.LogAsync(db, hub, HttpContext, "Update", "Device", device.Id.ToString(), $"Updated device '{device.Name}'");
        await db.SaveChangesAsync();
        // Interface-list overrides change how the cached config is read: start from fresh reads
        foreach (var poller in pollers) poller.InvalidateCache(device.Id);
        return Ok(ToDto(device));
    }

    /// <summary>
    /// Makes the next poll re-read every device's configuration (interfaces, addresses, VLANs,
    /// neighbors) instead of answering from the poll cache, which otherwise keeps it for up to 5 minutes.
    /// </summary>
    [HttpPost("refresh-config")]
    public IActionResult RefreshConfig()
    {
        foreach (var poller in pollers) poller.InvalidateCache(null);
        return NoContent();
    }

    /// <summary>
    /// Connects to the device and returns its interface list names so the UI can offer a picker.
    /// Returns an empty array if the device is unreachable or has no interface lists configured.
    /// </summary>
    [HttpGet("{id:guid}/interface-lists")]
    public async Task<ActionResult<string[]>> GetInterfaceLists(Guid id, CancellationToken ct)
    {
        var device = await db.Devices.FindAsync([id], ct);
        if (device is null) return NotFound();

        var password = credentials.Unprotect(device.EncryptedPassword);

        try
        {
            using var client = await MikrotikNetwork.Api.Services.RouterOsClient.ConnectAsync(
                device.Host, device.Port, TimeSpan.FromSeconds(5), ct);
            await client.LoginAsync(device.Username, password, ct);

            var rows = await client.ExecuteAsync("/interface/list/print", ct);
            var names = rows
                .Select(r => r.TryGetValue("name", out var n) ? n : null)
                .Where(n => !string.IsNullOrWhiteSpace(n))
                .Order()
                .ToArray();
            return Ok(names);
        }
        catch
        {
            // Device unreachable or not yet online — return empty list gracefully
            return Ok(Array.Empty<string>());
        }
    }

    /// <summary>
    /// Probes a RouterOS device with the supplied credentials (no device record required)
    /// and returns its interface list names. Used by the Add Device form to pre-populate
    /// the interface list pickers before the device is saved.
    /// </summary>
    [HttpPost("probe-interface-lists")]
    public async Task<ActionResult<string[]>> ProbeInterfaceLists([FromBody] ProbeInterfaceListsDto dto, CancellationToken ct)
    {
        try
        {
            using var client = await MikrotikNetwork.Api.Services.RouterOsClient.ConnectAsync(
                dto.Host, dto.Port, TimeSpan.FromSeconds(5), ct);
            await client.LoginAsync(dto.Username, dto.Password, ct);

            var rows = await client.ExecuteAsync("/interface/list/print", ct);
            var names = rows
                .Select(r => r.TryGetValue("name", out var n) ? n : null)
                .Where(n => !string.IsNullOrWhiteSpace(n))
                .Order()
                .ToArray();
            return Ok(names);
        }
        catch
        {
            return Ok(Array.Empty<string>());
        }
    }

    /// <summary>
    /// Deletes all ARP entries and clients attributed to this device so a fresh
    /// poll rebuilds the client list from scratch. Call after changing interface list config.
    /// </summary>
    [HttpPost("{id:guid}/reset-clients")]
    public async Task<IActionResult> ResetClients(Guid id, CancellationToken ct)
    {
        var device = await db.Devices.FindAsync([id], ct);
        if (device is null) return NotFound();

        // Delete all ARP entries for this device — the next poll will rebuild them
        // with the new LAN/WAN interface list boundaries.
        await db.ArpEntries.Where(a => a.DeviceId == id).ExecuteDeleteAsync(ct);

        // Clients are network-wide (no DeviceId FK). Mark all Mikrotik-sourced clients
        // as disconnected and zero their rates so the next poll re-detects them cleanly.
        var macs = await db.Clients
            .Where(c => c.Source == "Mikrotik" || c.Source == "Multiple")
            .ToListAsync(ct);
        foreach (var c in macs)
        {
            c.IsConnected = false;
            c.TxRate = 0;
            c.RxRate = 0;
        }
        await db.SaveChangesAsync(ct);

        return NoContent();
    }

    [HttpDelete("{id:guid}")]
    public async Task<IActionResult> Delete(Guid id)
    {
        var device = await db.Devices.FindAsync(id);
        if (device is null) return NotFound();

        var deviceName = device.Name;
        db.Devices.Remove(device);
        await AuditHelper.LogAsync(db, hub, HttpContext, "Delete", "Device", id.ToString(), $"Deleted device '{deviceName}'");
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
        d.PollingIntervalSeconds,
        d.DeviceType.ToSourceLabel()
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
}
