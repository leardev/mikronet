using System.Net.Sockets;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services;

public class DevicePollingService(
    IServiceScopeFactory scopeFactory,
    GeoIpService geoIp,
    UnifiApiService unifiApi,
    ILogger<DevicePollingService> logger) : BackgroundService
{
    private static readonly TimeSpan PollInterval = TimeSpan.FromSeconds(5);
    private static readonly TimeSpan ConnectTimeout = TimeSpan.FromSeconds(4);

    protected override async Task ExecuteAsync(CancellationToken stoppingToken)
    {
        await Task.Delay(TimeSpan.FromSeconds(5), stoppingToken);

        while (!stoppingToken.IsCancellationRequested)
        {
            try
            {
                await PollAllDevicesAsync(stoppingToken);
            }
            catch (Exception ex) when (ex is not OperationCanceledException)
            {
                logger.LogError(ex, "Error during device polling cycle");
            }

            await Task.Delay(PollInterval, stoppingToken);
        }
    }

    private async Task PollAllDevicesAsync(CancellationToken ct)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
        var devices = await db.Devices.ToListAsync(ct);

        var tasks = new List<Task>();

        // Poll Mikrotik devices in parallel
        if (devices.Count > 0)
        {
            logger.LogDebug("Polling {Count} Mikrotik devices in parallel", devices.Count);
            tasks.AddRange(devices.Select(device => PollDeviceWithOwnScopeAsync(device.Id, ct)));
        }

        // Poll UniFi in parallel alongside Mikrotik devices
        tasks.Add(PollUnifiAsync(ct));

        await Task.WhenAll(tasks);
    }

    private async Task PollDeviceWithOwnScopeAsync(Guid deviceId, CancellationToken ct)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
        var device = await db.Devices.FindAsync([deviceId], ct);
        if (device == null) return;

        await PollDeviceAsync(db, device, ct);
        await db.SaveChangesAsync(ct);
    }

    private async Task PollDeviceAsync(AppDbContext db, Device device, CancellationToken ct)
    {
        try
        {
            var password = System.Text.Encoding.UTF8.GetString(
                Convert.FromBase64String(device.EncryptedPassword));

            using var client = await RouterOsClient.ConnectAsync(device.Host, device.Port, ConnectTimeout, ct);
            await client.LoginAsync(device.Username, password, ct);

            // --- System info ---
            await PollSystemInfoAsync(client, device, ct);

            // --- ARP / Clients ---
            await PollArpEntriesAsync(client, db, device, ct);

            // --- DHCP leases (enrich hostnames) ---
            var dhcpHostnames = await FetchDhcpHostnamesAsync(client, ct);

            // Apply DHCP hostnames to ARP entries that lack them
            var arpEntries = await db.ArpEntries.Where(a => a.DeviceId == device.Id && a.Hostname == null).ToListAsync(ct);
            foreach (var arp in arpEntries)
            {
                if (dhcpHostnames.TryGetValue(arp.MacAddress.ToUpperInvariant(), out var hostname))
                    arp.Hostname = hostname;
            }

            // --- Firewall connections → Traffic + Geo ---
            await PollConnectionsAsync(client, db, device, ct);

            device.Status = DeviceStatus.Online;
            device.LastSeenAt = DateTime.UtcNow;
            logger.LogDebug("Device {Name} polled successfully", device.Name);
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested)
        {
            device.Status = DeviceStatus.Offline;
            logger.LogDebug("Device {Name} timed out", device.Name);
        }
        catch (SocketException)
        {
            device.Status = DeviceStatus.Offline;
            logger.LogDebug("Device {Name} is offline (socket error)", device.Name);
        }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            device.Status = DeviceStatus.Error;
            logger.LogWarning(ex, "Error polling device {Name}", device.Name);
        }
    }

    // ========== System Info ==========

    private async Task PollSystemInfoAsync(RouterOsClient client, Device device, CancellationToken ct)
    {
        var resource = await client.ExecuteSingleAsync("/system/resource/print", ct);
        if (resource != null)
        {
            if (resource.TryGetValue("cpu-load", out var cpuLoad) && double.TryParse(cpuLoad, out var cpu))
                device.CpuUsage = cpu;

            if (resource.TryGetValue("free-memory", out var freeMem) && long.TryParse(freeMem, out var free) &&
                resource.TryGetValue("total-memory", out var totalMem) && long.TryParse(totalMem, out var total))
            {
                device.MemoryTotal = total;
                device.MemoryUsed = total - free;
            }

            if (resource.TryGetValue("uptime", out var uptimeStr))
                device.UptimeSeconds = ParseRouterOsUptime(uptimeStr);

            if (resource.TryGetValue("board-name", out var boardName))
                device.Model = boardName;

            if (resource.TryGetValue("version", out var version))
                device.FirmwareVersion = version;
        }

        try
        {
            var routerboard = await client.ExecuteSingleAsync("/system/routerboard/print", ct);
            if (routerboard != null)
            {
                if (routerboard.TryGetValue("serial-number", out var serial))
                    device.SerialNumber = serial;
                if (routerboard.TryGetValue("model", out var model))
                    device.Model = model;
            }
        }
        catch { /* Not all devices support /system/routerboard */ }

        if (device.MacAddress == null)
        {
            try
            {
                var ifaces = await client.ExecuteAsync("/interface/print", ct);
                var firstMac = ifaces
                    .Where(i => i.ContainsKey("mac-address") && i.TryGetValue("type", out var t) && t == "ether")
                    .Select(i => i["mac-address"])
                    .FirstOrDefault();
                if (firstMac != null)
                    device.MacAddress = firstMac;
            }
            catch { }
        }
    }

    // ========== ARP Entries ==========

    private async Task PollArpEntriesAsync(RouterOsClient client, AppDbContext db, Device device, CancellationToken ct)
    {
        try
        {
            var arpList = await client.ExecuteAsync("/ip/arp/print", ct);
            var now = DateTime.UtcNow;

            var existing = await db.ArpEntries
                .Where(a => a.DeviceId == device.Id)
                .ToDictionaryAsync(a => a.MacAddress.ToUpperInvariant(), ct);

            var seenMacs = new HashSet<string>();

            foreach (var arp in arpList)
            {
                if (!arp.TryGetValue("address", out var ip)) continue;
                if (!arp.TryGetValue("mac-address", out var mac)) continue;

                var macUpper = mac.ToUpperInvariant();
                seenMacs.Add(macUpper);

                arp.TryGetValue("interface", out var iface);
                var isComplete = !arp.TryGetValue("complete", out var comp) || comp != "false";

                if (existing.TryGetValue(macUpper, out var entry))
                {
                    entry.IpAddress = ip;
                    entry.Interface = iface;
                    entry.IsComplete = isComplete;
                    entry.LastSeenAt = now;
                }
                else
                {
                    var newEntry = new ArpEntry
                    {
                        DeviceId = device.Id,
                        IpAddress = ip,
                        MacAddress = mac,
                        Interface = iface,
                        IsComplete = isComplete,
                        LastSeenAt = now
                    };
                    db.ArpEntries.Add(newEntry);
                    existing[macUpper] = newEntry;
                }
            }

            // Remove stale entries not seen in this poll
            var stale = existing.Where(kv => !seenMacs.Contains(kv.Key)).Select(kv => kv.Value).ToList();
            if (stale.Count > 0)
                db.ArpEntries.RemoveRange(stale);

            logger.LogDebug("Device {Name}: {Count} ARP entries", device.Name, seenMacs.Count);
        }
        catch (Exception ex)
        {
            logger.LogWarning(ex, "Failed to fetch ARP table from {Name}", device.Name);
        }
    }

    // ========== DHCP Hostnames ==========

    private static async Task<Dictionary<string, string>> FetchDhcpHostnamesAsync(RouterOsClient client, CancellationToken ct)
    {
        var result = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        try
        {
            var leases = await client.ExecuteAsync("/ip/dhcp-server/lease/print", ct);
            foreach (var lease in leases)
            {
                if (lease.TryGetValue("mac-address", out var mac) &&
                    lease.TryGetValue("host-name", out var hostname) &&
                    !string.IsNullOrWhiteSpace(hostname))
                {
                    result[mac.ToUpperInvariant()] = hostname;
                }
            }
        }
        catch
        {
            // Device may not have DHCP server configured
        }
        return result;
    }

    // ========== Connection Tracking → Traffic + Geo ==========

    private async Task PollConnectionsAsync(RouterOsClient client, AppDbContext db, Device device, CancellationToken ct)
    {
        try
        {
            var connections = await client.ExecuteAsync("/ip/firewall/connection/print", ct);
            var now = DateTime.UtcNow;
            var bucketTime = new DateTime(now.Year, now.Month, now.Day, now.Hour, 0, 0, DateTimeKind.Utc);

            // Aggregate by application
            var trafficAgg = new Dictionary<string, (string Protocol, int Port, string? DstIp, long TxBytes, long RxBytes)>();
            // Aggregate by country
            var geoAgg = new Dictionary<string, (string? CountryName, long TxBytes, long RxBytes, long Count)>();

            foreach (var conn in connections)
            {
                conn.TryGetValue("protocol", out var protocol);
                conn.TryGetValue("dst-address", out var dstAddrRaw);
                conn.TryGetValue("orig-bytes", out var origBytesStr);
                conn.TryGetValue("repl-bytes", out var replBytesStr);

                if (protocol == null || dstAddrRaw == null) continue;

                long.TryParse(origBytesStr ?? "0", out var txBytes);
                long.TryParse(replBytesStr ?? "0", out var rxBytes);

                var (dstIp, dstPort) = ParseAddress(dstAddrRaw);
                if (dstIp == null) continue;

                // Classify application
                var app = ApplicationClassifier.Classify(protocol, dstPort, dstIp);

                // Refine with GeoIP ASN data
                var geo = geoIp.Lookup(dstIp);
                if (geo != null)
                    app = ApplicationClassifier.RefineByAsn(app, geo.AsOrganization);

                // Aggregate traffic by app
                if (!trafficAgg.TryGetValue(app, out var existing))
                {
                    trafficAgg[app] = (protocol.ToUpperInvariant(), dstPort ?? 0, dstIp, txBytes, rxBytes);
                }
                else
                {
                    trafficAgg[app] = (existing.Protocol, existing.Port, existing.DstIp,
                        existing.TxBytes + txBytes, existing.RxBytes + rxBytes);
                }

                // Aggregate geo traffic
                if (geo != null && geo.CountryCode != "??")
                {
                    if (!geoAgg.TryGetValue(geo.CountryCode, out var geoEntry))
                    {
                        geoAgg[geo.CountryCode] = (geo.CountryName, txBytes, rxBytes, 1);
                    }
                    else
                    {
                        geoAgg[geo.CountryCode] = (geoEntry.CountryName,
                            geoEntry.TxBytes + txBytes, geoEntry.RxBytes + rxBytes, geoEntry.Count + 1);
                    }
                }
            }

            // Save traffic entries (one per app per poll)
            foreach (var (app, data) in trafficAgg)
            {
                db.TrafficEntries.Add(new TrafficEntry
                {
                    DeviceId = device.Id,
                    Timestamp = now,
                    Application = app.Length > 100 ? app[..100] : app,
                    Protocol = data.Protocol.Length > 10 ? data.Protocol[..10] : data.Protocol,
                    Port = data.Port,
                    TxBytes = data.TxBytes,
                    RxBytes = data.RxBytes,
                    SourceIp = null,
                    DestinationIp = data.DstIp,
                    DestinationCountry = geoIp.Lookup(data.DstIp ?? "")?.CountryCode
                });
            }

            // Upsert geo traffic summaries (hourly buckets)
            foreach (var (countryCode, data) in geoAgg)
            {
                var existingGeo = await db.GeoTrafficSummaries
                    .FirstOrDefaultAsync(g => g.BucketTime == bucketTime && g.CountryCode == countryCode, ct);

                if (existingGeo != null)
                {
                    existingGeo.TxBytes += data.TxBytes;
                    existingGeo.RxBytes += data.RxBytes;
                    existingGeo.ConnectionCount += data.Count;
                }
                else
                {
                    db.GeoTrafficSummaries.Add(new GeoTrafficSummary
                    {
                        BucketTime = bucketTime,
                        CountryCode = countryCode,
                        CountryName = data.CountryName,
                        TxBytes = data.TxBytes,
                        RxBytes = data.RxBytes,
                        ConnectionCount = data.Count
                    });
                }
            }

            logger.LogDebug("Device {Name}: {Conn} connections → {Apps} apps, {Countries} countries",
                device.Name, connections.Count, trafficAgg.Count, geoAgg.Count);
        }
        catch (Exception ex)
        {
            logger.LogWarning(ex, "Failed to fetch connection tracking from {Name}", device.Name);
        }
    }

    // ========== UniFi Polling ==========

    private async Task PollUnifiAsync(CancellationToken ct)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();

        var config = await db.UnifiConfigs.FirstOrDefaultAsync(ct);
        if (config is null || !config.Enabled || config.SiteName is null)
            return;

        var apiKey = System.Text.Encoding.UTF8.GetString(
            Convert.FromBase64String(config.EncryptedApiKey));

        try
        {
            // Fetch devices
            var apiDevices = await unifiApi.GetDevicesAsync(config.ApiHost, apiKey, config.SiteName);
            var existingDevices = await db.UnifiDevices.Where(d => d.UnifiConfigId == config.Id).ToListAsync(ct);
            db.UnifiDevices.RemoveRange(existingDevices);
            foreach (var d in apiDevices)
            {
                string? deviceType = null;
                if (d.Features is { Count: > 0 })
                {
                    if (d.Features.Contains("accessPoint")) deviceType = "AP";
                    else if (d.Features.Contains("switching")) deviceType = "Switch";
                    else if (d.Features.Contains("gateway")) deviceType = "Gateway";
                    else deviceType = d.Features[0];
                }

                var uDevice = new UnifiDevice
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
                };

                // Fetch per-device stats for uptime
                if (d.Id is not null)
                {
                    try
                    {
                        var stats = await unifiApi.GetDeviceStatsAsync(config.ApiHost, apiKey, config.SiteName, d.Id);
                        if (stats?.UptimeSec != null)
                            uDevice.UptimeSeconds = stats.UptimeSec;
                    }
                    catch { /* stats are optional */ }
                }

                db.UnifiDevices.Add(uDevice);
            }

            // Fetch clients
            var apiClients = await unifiApi.GetClientsAsync(config.ApiHost, apiKey, config.SiteName);
            var existingClients = await db.UnifiClients.Where(c => c.UnifiConfigId == config.Id).ToListAsync(ct);
            db.UnifiClients.RemoveRange(existingClients);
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

            // Fetch networks
            var apiNetworks = await unifiApi.GetNetworksAsync(config.ApiHost, apiKey, config.SiteName);
            var existingNetworks = await db.UnifiNetworks.Where(n => n.UnifiConfigId == config.Id).ToListAsync(ct);
            db.UnifiNetworks.RemoveRange(existingNetworks);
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

            config.LastPolledAt = DateTime.UtcNow;
            config.ConnectionStatus = "Connected";
            await db.SaveChangesAsync(ct);

            logger.LogDebug("UniFi polled: {Devices} devices, {Clients} clients, {Networks} networks",
                apiDevices.Count, apiClients.Count, apiNetworks.Count);
        }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            logger.LogWarning(ex, "UniFi polling failed");
            config.ConnectionStatus = "Error";
            await db.SaveChangesAsync(ct);
        }
    }

    // ========== Helpers ==========

    private static (string? Ip, int? Port) ParseAddress(string addrRaw)
    {
        // Format: "1.2.3.4:443" or just "1.2.3.4"
        var colonIdx = addrRaw.LastIndexOf(':');
        if (colonIdx > 0 && int.TryParse(addrRaw[(colonIdx + 1)..], out var port))
            return (addrRaw[..colonIdx], port);
        return (addrRaw, null);
    }

    private static long ParseRouterOsUptime(string uptime)
    {
        long total = 0;
        var num = 0L;
        foreach (var c in uptime)
        {
            if (char.IsDigit(c))
            {
                num = num * 10 + (c - '0');
            }
            else
            {
                total += c switch
                {
                    'w' => num * 7 * 86400,
                    'd' => num * 86400,
                    'h' => num * 3600,
                    'm' => num * 60,
                    's' => num,
                    _ => 0
                };
                num = 0;
            }
        }
        return total;
    }
}
