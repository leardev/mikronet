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
public class UnifiController(AppDbContext db, UnifiApiService unifiApi, CredentialProtectionService credentials, IServiceScopeFactory scopeFactory, IHubContext<NetworkHub> hub) : ControllerBase
{
    // === Config CRUD ===

    [HttpGet("config")]
    public async Task<ActionResult<UnifiConfigDto?>> GetConfig()
    {
        var config = await db.UnifiConfigs.FirstOrDefaultAsync();
        if (config is null) return NoContent();
        return Ok(ToDto(config));
    }

    [HttpPost("config")]
    public async Task<ActionResult<UnifiConfigDto>> CreateConfig([FromBody] UnifiConfigCreateDto dto)
    {
        // Only allow one config
        var existing = await db.UnifiConfigs.FirstOrDefaultAsync();
        if (existing is not null)
            return Conflict(new { error = "UniFi config already exists. Use PUT to update." });

        var config = new UnifiConfig
        {
            Id = Guid.NewGuid(),
            ApiHost = dto.ApiHost.TrimEnd('/'),
            EncryptedApiKey = credentials.Protect(dto.ApiKey),
            SiteName = dto.SiteName,
            PollingIntervalSeconds = dto.PollingIntervalSeconds,
            TrustSelfSignedCert = dto.TrustSelfSignedCert,
            CreatedAt = DateTime.UtcNow
        };

        // Save immediately, test connection in background
        config.ConnectionStatus = "Pending";
        db.UnifiConfigs.Add(config);
        await AuditHelper.LogAsync(db, hub, HttpContext, "Create", "UnifiConfig", config.Id.ToString(), $"Created UniFi config for {config.ApiHost}");
        await db.SaveChangesAsync();

        // Fire-and-forget connection test
        var configId = config.Id;
        var apiHost = config.ApiHost;
        var apiKey = dto.ApiKey;
        var trustSelfSigned = config.TrustSelfSignedCert;
        _ = Task.Run(async () =>
        {
            try
            {
                var status = await unifiApi.TestConnectionAsync(apiHost, apiKey, trustSelfSigned);
                using var scope = scopeFactory.CreateScope();
                var scopedDb = scope.ServiceProvider.GetRequiredService<AppDbContext>();
                var c = await scopedDb.UnifiConfigs.FindAsync(configId);
                if (c is not null) { c.ConnectionStatus = status; await scopedDb.SaveChangesAsync(); }
            }
            catch { /* logged inside TestConnectionAsync */ }
        });

        return CreatedAtAction(nameof(GetConfig), ToDto(config));
    }

    [HttpPut("config")]
    public async Task<ActionResult<UnifiConfigDto>> UpdateConfig([FromBody] UnifiConfigUpdateDto dto)
    {
        var config = await db.UnifiConfigs.FirstOrDefaultAsync();
        if (config is null) return NotFound();

        if (dto.ApiHost is not null) config.ApiHost = dto.ApiHost.TrimEnd('/');
        if (dto.SiteName is not null) config.SiteName = dto.SiteName;
        if (dto.Enabled.HasValue) config.Enabled = dto.Enabled.Value;
        if (dto.PollingIntervalSeconds.HasValue) config.PollingIntervalSeconds = dto.PollingIntervalSeconds.Value;
        if (dto.TrustSelfSignedCert.HasValue) config.TrustSelfSignedCert = dto.TrustSelfSignedCert.Value;

        string apiKey = credentials.Unprotect(config.EncryptedApiKey);
        if (dto.ApiKey is not null)
        {
            apiKey = dto.ApiKey;
            config.EncryptedApiKey = credentials.Protect(dto.ApiKey);
        }

        // Save immediately, test connection in background
        config.ConnectionStatus = "Pending";
        await AuditHelper.LogAsync(db, hub, HttpContext, "Update", "UnifiConfig", config.Id.ToString(), $"Updated UniFi config");
        await db.SaveChangesAsync();

        // Fire-and-forget connection test
        var configId = config.Id;
        var host = config.ApiHost;
        var key = apiKey;
        var trustSelfSigned = config.TrustSelfSignedCert;
        _ = Task.Run(async () =>
        {
            try
            {
                var status = await unifiApi.TestConnectionAsync(host, key, trustSelfSigned);
                using var scope = scopeFactory.CreateScope();
                var scopedDb = scope.ServiceProvider.GetRequiredService<AppDbContext>();
                var c = await scopedDb.UnifiConfigs.FindAsync(configId);
                if (c is not null) { c.ConnectionStatus = status; await scopedDb.SaveChangesAsync(); }
            }
            catch { /* logged inside TestConnectionAsync */ }
        });

        return Ok(ToDto(config));
    }

    [HttpDelete("config")]
    public async Task<IActionResult> DeleteConfig()
    {
        var config = await db.UnifiConfigs.FirstOrDefaultAsync();
        if (config is null) return NotFound();

        // Cascade deletes will clean up devices/clients/networks
        db.UnifiConfigs.Remove(config);
        await AuditHelper.LogAsync(db, hub, HttpContext, "Delete", "UnifiConfig", config.Id.ToString(), $"Deleted UniFi config for {config.ApiHost}");
        await db.SaveChangesAsync();
        return NoContent();
    }

    // === Sites (live from UniFi API) ===

    [HttpGet("sites")]
    public async Task<ActionResult<List<UnifiSiteDto>>> GetSites([FromQuery] string? apiHost, [FromQuery] string? apiKey, [FromQuery] bool? trustSelfSignedCert)
    {
        // Use provided params or fall back to stored config
        string host, key;
        bool trustSelfSigned;
        if (apiHost is not null && apiKey is not null)
        {
            host = apiHost;
            key = apiKey;
            trustSelfSigned = trustSelfSignedCert ?? false;
        }
        else
        {
            var config = await db.UnifiConfigs.FirstOrDefaultAsync();
            if (config is null) return BadRequest(new { error = "No UniFi config. Provide apiHost and apiKey query params." });
            host = config.ApiHost;
            key = credentials.Unprotect(config.EncryptedApiKey);
            trustSelfSigned = config.TrustSelfSignedCert;
        }

        try
        {
            var sites = await unifiApi.GetSitesAsync(host, key, trustSelfSigned);
            return Ok(sites);
        }
        catch (Exception ex)
        {
            return BadRequest(new { error = $"Failed to fetch sites: {ex.Message}" });
        }
    }

    // === Sync (pull data from UniFi into local DB) ===

    [HttpPost("sync")]
    public async Task<ActionResult<object>> Sync()
    {
        var config = await db.UnifiConfigs.FirstOrDefaultAsync();
        if (config is null) return NotFound(new { error = "No UniFi config." });
        if (config.SiteName is null) return BadRequest(new { error = "Site not configured." });

        var apiKey = credentials.Unprotect(config.EncryptedApiKey);

        try
        {
            // Fetch all data in parallel
            var devicesTask = unifiApi.GetDevicesAsync(config.ApiHost, apiKey, config.SiteName, config.TrustSelfSignedCert);
            var clientsTask = unifiApi.GetClientsAsync(config.ApiHost, apiKey, config.SiteName, config.TrustSelfSignedCert);
            var networksTask = unifiApi.GetNetworksAsync(config.ApiHost, apiKey, config.SiteName, config.TrustSelfSignedCert);
            var broadcastsTask = unifiApi.GetWifiBroadcastsAsync(config.ApiHost, apiKey, config.SiteName, config.TrustSelfSignedCert);
            await Task.WhenAll(devicesTask, clientsTask, networksTask, broadcastsTask);

            var apiDevices = devicesTask.Result;
            var apiClients = clientsTask.Result;
            var apiNetworks = networksTask.Result;
            var apiBroadcasts = broadcastsTask.Result;

            // Remove existing data
            var existingDevices = await db.UnifiDevices.Where(d => d.UnifiConfigId == config.Id).ToListAsync();
            db.UnifiDevices.RemoveRange(existingDevices);
            var existingClients = await db.UnifiClients.Where(c => c.UnifiConfigId == config.Id).ToListAsync();
            db.UnifiClients.RemoveRange(existingClients);
            var existingNetworks = await db.UnifiNetworks.Where(n => n.UnifiConfigId == config.Id).ToListAsync();
            db.UnifiNetworks.RemoveRange(existingNetworks);
            var existingBroadcasts = await db.UnifiWifiBroadcasts.Where(b => b.UnifiConfigId == config.Id).ToListAsync();
            db.UnifiWifiBroadcasts.RemoveRange(existingBroadcasts);

            // Sync devices
            foreach (var d in apiDevices)
            {
                // Derive device type from features list
                string? deviceType = null;
                if (d.Features is { Count: > 0 })
                {
                    if (d.Features.Contains("accessPoint")) deviceType = "AP";
                    else if (d.Features.Contains("switching")) deviceType = "Switch";
                    else if (d.Features.Contains("gateway")) deviceType = "Gateway";
                    else deviceType = d.Features[0];
                }

                db.UnifiDevices.Add(new UnifiDevice
                {
                    UnifiConfigId = config.Id,
                    Name = d.Name,
                    Mac = d.MacAddress ?? "",
                    Model = d.Model,
                    FirmwareVersion = d.FirmwareVersion,
                    Status = d.State ?? "Unknown",
                    Ip = d.IpAddress,
                    DeviceType = deviceType,
                    LastSeenAt = DateTime.UtcNow
                });
            }

            // Sync clients
            foreach (var c in apiClients)
            {
                db.UnifiClients.Add(new UnifiClient
                {
                    UnifiConfigId = config.Id,
                    Hostname = c.Name,
                    Ip = c.IpAddress,
                    Mac = c.Id ?? "",
                    IsWired = string.Equals(c.Type, "WIRED", StringComparison.OrdinalIgnoreCase),
                    LastSeenAt = DateTime.UtcNow
                });
            }

            // Sync networks
            foreach (var n in apiNetworks)
            {
                db.UnifiNetworks.Add(new UnifiNetwork
                {
                    UnifiConfigId = config.Id,
                    Name = n.Name ?? "",
                    VlanId = n.VlanId,
                    Purpose = n.Management,
                    DhcpEnabled = n.Enabled ?? false,
                    LastUpdatedAt = DateTime.UtcNow
                });
            }

            // Sync WiFi broadcasts
            foreach (var b in apiBroadcasts)
            {
                var freqs = b.BroadcastingFrequenciesGHz != null
                    ? string.Join(",", b.BroadcastingFrequenciesGHz.Select(f => f.ToString("0.#")))
                    : null;
                db.UnifiWifiBroadcasts.Add(new UnifiWifiBroadcast
                {
                    UnifiConfigId = config.Id,
                    BroadcastId = b.Id ?? "",
                    Name = b.Name ?? "",
                    Enabled = b.Enabled ?? false,
                    HideName = b.HideName ?? false,
                    SecurityType = b.SecurityConfiguration?.Type,
                    WifiType = b.Type,
                    BroadcastingFrequencies = freqs,
                    ClientIsolationEnabled = b.ClientIsolationEnabled ?? false,
                    BroadcastingDeviceFilterType = b.BroadcastingDeviceFilter?.Type,
                    LastUpdatedAt = DateTime.UtcNow
                });
            }

            config.LastPolledAt = DateTime.UtcNow;
            config.ConnectionStatus = "Connected";
            await db.SaveChangesAsync();

            return Ok(new { devices = apiDevices.Count, clients = apiClients.Count, networks = apiNetworks.Count, wifiBroadcasts = apiBroadcasts.Count });
        }
        catch (Exception ex)
        {
            config.ConnectionStatus = "Error";
            await db.SaveChangesAsync();
            return BadRequest(new { error = $"Sync failed: {ex.Message}" });
        }
    }

    // === Cached data endpoints ===

    [HttpGet("devices")]
    public async Task<ActionResult<List<UnifiDeviceDto>>> GetDevices()
    {
        var config = await db.UnifiConfigs.FirstOrDefaultAsync();
        if (config is null) return Ok(new List<UnifiDeviceDto>());

        var devices = await db.UnifiDevices
            .Where(d => d.UnifiConfigId == config.Id)
            .OrderBy(d => d.Name)
            .Select(d => new UnifiDeviceDto(d.Id.ToString(), d.Name, d.Mac, d.Model, d.FirmwareVersion, d.Status, d.Ip, d.UptimeSeconds, d.DeviceType, d.LastSeenAt))
            .ToListAsync();

        return Ok(devices);
    }

    [HttpGet("clients")]
    public async Task<ActionResult<List<UnifiClientDto>>> GetClients()
    {
        var config = await db.UnifiConfigs.FirstOrDefaultAsync();
        if (config is null) return Ok(new List<UnifiClientDto>());

        var clients = await db.UnifiClients
            .Where(c => c.UnifiConfigId == config.Id)
            .OrderBy(c => c.Hostname)
            .Select(c => new UnifiClientDto(c.Id.ToString(), c.Hostname, c.Ip, c.Mac, c.IsWired ? "WIRED" : "WIRELESS", null, c.LastSeenAt))
            .ToListAsync();

        return Ok(clients);
    }

    [HttpGet("networks")]
    public async Task<ActionResult<List<UnifiNetworkDto>>> GetNetworks()
    {
        var config = await db.UnifiConfigs.FirstOrDefaultAsync();
        if (config is null) return Ok(new List<UnifiNetworkDto>());

        var networks = await db.UnifiNetworks
            .Where(n => n.UnifiConfigId == config.Id)
            .OrderBy(n => n.Name)
            .Select(n => new UnifiNetworkDto(n.Id.ToString(), n.Name, n.Purpose, n.VlanId, n.DhcpEnabled, false, n.LastUpdatedAt))
            .ToListAsync();

        return Ok(networks);
    }

    [HttpGet("wifi/broadcasts")]
    public async Task<ActionResult<List<UnifiWifiBroadcastDto>>> GetWifiBroadcasts()
    {
        var config = await db.UnifiConfigs.FirstOrDefaultAsync();
        if (config is null) return Ok(new List<UnifiWifiBroadcastDto>());

        var broadcasts = await db.UnifiWifiBroadcasts
            .Where(b => b.UnifiConfigId == config.Id)
            .OrderBy(b => b.Name)
            .Select(b => new UnifiWifiBroadcastDto(
                b.Id.ToString(), b.Name, b.Enabled, b.HideName,
                b.SecurityType, b.WifiType, b.BroadcastingFrequencies,
                b.ClientIsolationEnabled, b.BroadcastingDeviceFilterType, b.LastUpdatedAt))
            .ToListAsync();

        return Ok(broadcasts);
    }

    // === Helpers ===

    private static UnifiConfigDto ToDto(UnifiConfig c) => new(
        c.Id, c.ApiHost, c.SiteName, c.Enabled,
        c.PollingIntervalSeconds, c.ConnectionStatus,
        c.TrustSelfSignedCert, c.CreatedAt, c.LastPolledAt
    );
}
