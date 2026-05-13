using System.Collections.Concurrent;
using System.Net.Sockets;
using Microsoft.AspNetCore.SignalR;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services;

public class DevicePollingService(
    IServiceScopeFactory scopeFactory,
    GeoIpService geoIp,
    UnifiApiService unifiApi,
    MacVendorService macVendor,
    CredentialProtectionService credentials,
    AlertService alertService,
    IHubContext<NetworkHub> hub,
    ILogger<DevicePollingService> logger) : BackgroundService
{
    private static readonly TimeSpan PollInterval = TimeSpan.FromSeconds(5);
    private static readonly TimeSpan ConnectTimeout = TimeSpan.FromSeconds(60);

    // Track in-flight poll tasks per device — skip cycle if previous is still running
    private readonly ConcurrentDictionary<Guid, Task> _deviceTasks = new();

    // Track when we last polled each device so we can compute accurate elapsed time for rates
    private readonly ConcurrentDictionary<Guid, DateTime> _deviceLastPollTime = new();

    // Track previous connection byte totals per device to compute deltas
    private readonly ConcurrentDictionary<string, long> _prevConnectionBytes = new();

    // Reverse DNS cache: IP → domain name (populated from RouterOS DNS cache + PTR lookups)
    private readonly ConcurrentDictionary<string, string> _dnsReverseMap = new(StringComparer.OrdinalIgnoreCase);

    // Cache of IPs we've already attempted PTR lookups for (to avoid repeated failures)
    private readonly ConcurrentDictionary<string, bool> _ptrAttempted = new(StringComparer.OrdinalIgnoreCase);

    // Live active geo traffic snapshot — rebuilt every poll cycle from current connections
    private volatile IReadOnlyList<ActiveGeoCountryDto> _activeGeoCountries = [];
    public IReadOnlyList<ActiveGeoCountryDto> ActiveGeoCountries => _activeGeoCountries;

    // Set of MAC addresses reported as connected by the UniFi API (shared between polls)
    private volatile HashSet<string> _unifiConnectedMacs = new(StringComparer.OrdinalIgnoreCase);

    // Persistent RouterOS connections per device (keyed by device ID)
    private readonly ConcurrentDictionary<Guid, RouterOsClient> _persistentClients = new();

    /// <summary>Get or create a persistent RouterOS connection for a device. Reconnects on failure.</summary>
    private async Task<RouterOsClient> GetOrConnectAsync(Device device, string password, CancellationToken ct)
    {
        if (_persistentClients.TryGetValue(device.Id, out var existing))
        {
            try
            {
                // Health check: run a lightweight command
                await existing.ExecuteAsync("/system/identity/print", ct);
                return existing;
            }
            catch
            {
                // Connection is stale — dispose and reconnect
                try { existing.Dispose(); } catch { /* ignore */ }
                _persistentClients.TryRemove(device.Id, out _);
            }
        }

        var client = await RouterOsClient.ConnectAsync(device.Host, device.Port, ConnectTimeout, ct);
        await client.LoginAsync(device.Username, password, ct);
        _persistentClients[device.Id] = client;
        return client;
    }

    private void DisposeDeviceConnection(Guid deviceId)
    {
        if (_persistentClients.TryRemove(deviceId, out var client))
        {
            try { client.Dispose(); } catch { /* ignore */ }
        }
    }

    public override async Task StopAsync(CancellationToken cancellationToken)
    {
        await base.StopAsync(cancellationToken);
        foreach (var kvp in _persistentClients)
        {
            try { kvp.Value.Dispose(); } catch { /* ignore */ }
        }
        _persistentClients.Clear();
    }

    protected override async Task ExecuteAsync(CancellationToken stoppingToken)
    {
        await Task.Delay(TimeSpan.FromSeconds(5), stoppingToken);

        // Load MAC vendor database in the background
        _ = macVendor.TryLoadFullDatabaseAsync();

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

        // Poll UniFi FIRST so _unifiConnectedMacs is populated before device polls
        // check it. Running in parallel caused a race condition where the Mikrotik poll
        // would overwrite IsConnected=false while UniFi had already set LastSeenAt=now,
        // resulting in "Disconnected — Last seen 22s ago" on every cycle.
        await PollUnifiAsync(ct);

        var tasks = new List<Task>();

        // Poll Mikrotik devices in parallel — skip any device whose previous poll is still running
        if (devices.Count > 0)
        {
            logger.LogDebug("Polling {Count} Mikrotik devices in parallel", devices.Count);
            foreach (var device in devices)
            {
                if (_deviceTasks.TryGetValue(device.Id, out var existing) && !existing.IsCompleted)
                {
                    logger.LogDebug("Device {Name}: previous poll still running, skipping cycle", device.Name);
                    continue;
                }
                var task = PollDeviceWithOwnScopeAsync(device.Id, ct);
                _deviceTasks[device.Id] = task;
                tasks.Add(task);
            }
        }

        // Poll latency targets
        tasks.Add(PollLatencyAsync(ct));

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
            var now = DateTime.UtcNow;
            var elapsedSeconds = _deviceLastPollTime.TryGetValue(device.Id, out var lastPoll)
                ? Math.Max(1.0, (now - lastPoll).TotalSeconds)
                : PollInterval.TotalSeconds;
            _deviceLastPollTime[device.Id] = now;

            var password = credentials.Unprotect(device.EncryptedPassword);

            var client = await GetOrConnectAsync(device, password, ct);

            // --- System info ---
            await PollSystemInfoAsync(client, device, ct);

            // --- Detect LAN interfaces (from per-device config or auto-detection) ---
            var lanInterfaces = await FetchLanInterfacesAsync(client, device, ct);

            // --- Collect the router's own IPs to exclude from client list ---
            var routerOwnIps = await FetchRouterOwnIpsAsync(client, ct);

            // --- ARP / Clients ---
            var secondaryIpsByMac = await PollArpEntriesAsync(client, db, device, lanInterfaces, routerOwnIps, ct);

            // --- DHCP leases (enrich hostnames) ---
            var dhcpHostnames = await FetchDhcpHostnamesAsync(client, ct);

            // Apply DHCP hostnames to ARP entries that lack them
            var arpEntries = await db.ArpEntries.Where(a => a.DeviceId == device.Id && a.Hostname == null).ToListAsync(ct);
            foreach (var arp in arpEntries)
            {
                if (dhcpHostnames.TryGetValue(arp.MacAddress.ToUpperInvariant(), out var hostname))
                    arp.Hostname = hostname;
            }

            // --- DNS cache → reverse IP→domain map (if enabled) ---
            var dnsEnrichment = await db.AppSettings.FindAsync(["traffic.dnsEnrichment"], ct);
            if (dnsEnrichment == null || dnsEnrichment.Value == "true")
                await PollDnsCacheAsync(client, ct);

            // --- Firewall connections → Traffic + Geo + per-client bandwidth ---
            var (perClientBytes, localSubnets, routerOwnBytes) = await PollConnectionsWithClientBytesAsync(client, db, device, lanInterfaces, routerOwnIps, ct);

            // --- Sync unified Client records from ARP + connection data ---
            await SyncMikrotikClientsAsync(db, device, dhcpHostnames, perClientBytes, localSubnets, routerOwnBytes, routerOwnIps, secondaryIpsByMac, elapsedSeconds, ct);

            // --- LLDP/CDP neighbors → Topology links ---
            await PollTopologyAsync(client, db, device, ct);

            var prevStatus = device.Status;
            device.Status = DeviceStatus.Online;
            device.LastSeenAt = DateTime.UtcNow;

            // Fire alerts on status change and high resource usage
            if (prevStatus != DeviceStatus.Online)
            {
                alertService.Enqueue(AlertEventType.DeviceOnline, $"Device '{device.Name}' is now online", device.Id.ToString());
                await hub.DeviceStatusChanged(device.Id, device.Name, "Online");
            }
            if (device.CpuUsage > 90)
                alertService.Enqueue(AlertEventType.HighCpu, $"Device '{device.Name}' CPU at {device.CpuUsage:F0}%", device.Id.ToString());
            if (device.MemoryUsed.HasValue && device.MemoryTotal.HasValue && device.MemoryTotal > 0)
            {
                var memPct = 100.0 * device.MemoryUsed.Value / device.MemoryTotal.Value;
                if (memPct > 90)
                    alertService.Enqueue(AlertEventType.HighMemory, $"Device '{device.Name}' memory at {memPct:F0}%", device.Id.ToString());
            }

            // Broadcast metrics update
            await hub.MetricsUpdated();

            logger.LogDebug("Device {Name} polled successfully", device.Name);
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested)
        {
            DisposeDeviceConnection(device.Id);
            device.Status = DeviceStatus.Offline;
            alertService.Enqueue(AlertEventType.DeviceOffline, $"Device '{device.Name}' timed out", device.Id.ToString());
            await hub.DeviceStatusChanged(device.Id, device.Name, "Offline");
            logger.LogDebug("Device {Name} timed out", device.Name);
        }
        catch (SocketException)
        {
            DisposeDeviceConnection(device.Id);
            device.Status = DeviceStatus.Offline;
            alertService.Enqueue(AlertEventType.DeviceOffline, $"Device '{device.Name}' is offline (socket error)", device.Id.ToString());
            await hub.DeviceStatusChanged(device.Id, device.Name, "Offline");
            logger.LogDebug("Device {Name} is offline (socket error)", device.Name);
        }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            DisposeDeviceConnection(device.Id);
            device.Status = DeviceStatus.Error;
            alertService.Enqueue(AlertEventType.DeviceOffline, $"Device '{device.Name}' error: {ex.Message}", device.Id.ToString());
            await hub.DeviceStatusChanged(device.Id, device.Name, "Error");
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

    private async Task<Dictionary<string, HashSet<string>>> PollArpEntriesAsync(RouterOsClient client, AppDbContext db, Device device, HashSet<string> lanInterfaces, HashSet<string> routerOwnIps, CancellationToken ct)
    {
        var secondaryIpsByMac = new Dictionary<string, HashSet<string>>(StringComparer.OrdinalIgnoreCase);
        try
        {
            var arpList = await client.ExecuteAsync("/ip/arp/print", ct);

            // IPv6 — try neighbor discovery table; graceful no-op if IPv6 is disabled
            List<Dictionary<string, string>> ndList = [];
            try { ndList = await client.ExecuteAsync("/ipv6/neighbor/print", ct); }
            catch { /* IPv6 not enabled on this device */ }

            var now = DateTime.UtcNow;

            // Debug: log raw counts and first entry to diagnose filtering
            logger.LogDebug("Device {Name}: raw ARP count={Arp}, raw ND count={Nd}, LAN interfaces={Lan}",
                device.Name, arpList.Count, ndList.Count, string.Join(",", lanInterfaces));
            if (arpList.Count > 0)
            {
                var sample = arpList[0];
                logger.LogDebug("Device {Name}: ARP sample fields: {Fields}",
                    device.Name, string.Join(", ", sample.Select(kv => $"{kv.Key}={kv.Value}")));
            }

            var existing = await db.ArpEntries
                .Where(a => a.DeviceId == device.Id)
                .ToDictionaryAsync(a => a.MacAddress.ToUpperInvariant(), ct);

            // Best candidate per MAC: (bestIpv4, ipv4Complete, bestIpv6, iface)
            // Skip link-local (169.254.x.x / fe80::) — self-assigned IPs add noise.
            // Only include entries from LAN interfaces — skip WAN, VPN, tunnel interfaces.
            // When quality is equal, prefer the IP already stored in DB to prevent oscillation.
            var candidates = new Dictionary<string, (string? Ip4, bool Ip4Complete, HashSet<string> Ip6s, string? Iface, HashSet<string> AllIp4s)>(StringComparer.OrdinalIgnoreCase);

            foreach (var arp in arpList)
            {
                if (!arp.TryGetValue("address", out var ip)) continue;
                if (!arp.TryGetValue("mac-address", out var mac)) continue;
                if (IsLinkLocalIp(ip)) continue;
                if (routerOwnIps.Contains(ip)) continue; // skip the router's own IPs

                arp.TryGetValue("interface", out var iface);
                if (lanInterfaces.Count > 0 && (iface == null || !lanInterfaces.Contains(iface))) continue; // only LAN interfaces

                var isComplete = !arp.TryGetValue("complete", out var comp) || comp != "false";

                if (!candidates.TryGetValue(mac, out var c))
                {
                    candidates[mac] = (ip, isComplete, [], iface, [ip]);
                }
                else
                {
                    // Always track all IPv4 addresses for this MAC
                    c.AllIp4s.Add(ip);

                    if (isComplete && !c.Ip4Complete)
                    {
                        // Strictly better
                        candidates[mac] = (ip, true, c.Ip6s, iface ?? c.Iface, c.AllIp4s);
                    }
                    else if (isComplete == c.Ip4Complete)
                    {
                        // Equal quality — prefer DB-stable IP to avoid oscillation
                        var macUp = mac.ToUpperInvariant();
                        if (existing.TryGetValue(macUp, out var dbEntry) && dbEntry.IpAddress == ip)
                            candidates[mac] = (ip, isComplete, c.Ip6s, iface ?? c.Iface, c.AllIp4s);
                    }
                }
            }

            foreach (var nd in ndList)
            {
                if (!nd.TryGetValue("address", out var ip)) continue;
                if (!nd.TryGetValue("mac-address", out var mac)) continue;
                if (IsLinkLocalIp(ip)) continue; // skip fe80:: link-local
                if (routerOwnIps.Contains(ip)) continue; // skip the router's own IPv6

                // Skip unresolved/stale entries — RouterOS ND cache keeps these indefinitely
                // which causes runaway accumulation of privacy-extension addresses.
                if (nd.TryGetValue("status", out var ndStatus) &&
                    (ndStatus == "incomplete" || ndStatus == "failed" || ndStatus == "noarp"))
                    continue;

                nd.TryGetValue("interface", out var iface);
                if (lanInterfaces.Count > 0 && (iface == null || !lanInterfaces.Contains(iface))) continue; // only LAN interfaces

                if (!candidates.TryGetValue(mac, out var c))
                {
                    candidates[mac] = (null, false, [ip], iface, []);
                }
                else
                {
                    // Cap at 10 IPv6 addresses per MAC to bound the stored string length
                    if (c.Ip6s.Count < 10)
                        c.Ip6s.Add(ip);
                    if (c.Iface == null && iface != null)
                        candidates[mac] = (c.Ip4, c.Ip4Complete, c.Ip6s, iface, c.AllIp4s);
                }
            }

            // For RouterOS switches the ARP table only contains the switch's own management IP.
            // Query the bridge forwarding database to discover all hosts on each port, then
            // cross-reference with IP addresses already known from other devices (e.g. the router).
            var bridgeHostnames = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            if (device.DeviceType == DeviceType.RouterOsSwitch)
            {
                try
                {
                    var bridgeHosts = await client.ExecuteAsync("/interface/bridge/host/print", ct);

                    // Build MAC→{IP,hostname} map from every other device so we can enrich bridge-only entries.
                    var crossDeviceIps = await db.ArpEntries
                        .Where(a => a.DeviceId != device.Id && a.IpAddress != "")
                        .Select(a => new { MacUp = a.MacAddress.ToUpper(), a.IpAddress, a.Ipv6Address, a.Hostname })
                        .ToListAsync(ct);

                    var knownIpByMac = new Dictionary<string, (string Ip4, string? Ip6, string? Hostname)>(StringComparer.OrdinalIgnoreCase);
                    foreach (var row in crossDeviceIps)
                    {
                        if (!knownIpByMac.ContainsKey(row.MacUp))
                            knownIpByMac[row.MacUp] = (row.IpAddress, row.Ipv6Address, row.Hostname);
                    }

                    foreach (var host in bridgeHosts)
                    {
                        if (!host.TryGetValue("mac-address", out var mac)) continue;
                        // Skip the bridge's own MACs and static entries
                        if (host.TryGetValue("local", out var local) && local == "true") continue;
                        if (host.TryGetValue("dynamic", out var dyn) && dyn == "false") continue;
                        // Skip multicast/broadcast (first octet LSB set)
                        if (mac.Length >= 2 && (Convert.ToByte(mac[..2], 16) & 1) != 0) continue;

                        host.TryGetValue("on-interface", out var bridgePort);

                        if (candidates.TryGetValue(mac, out var existing2) && existing2.Ip4 != null)
                        {
                            // Already have this MAC with an IP — just fill in the port if missing
                            if (existing2.Iface == null && bridgePort != null)
                                candidates[mac] = (existing2.Ip4, existing2.Ip4Complete, existing2.Ip6s, bridgePort, existing2.AllIp4s);
                        }
                        else if (knownIpByMac.TryGetValue(mac.ToUpperInvariant(), out var known))
                        {
                            // IP not in this switch's ARP table but known from the router — add it
                            var ip6Set = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                            if (known.Ip6 != null)
                                foreach (var a in known.Ip6.Split(',', StringSplitOptions.RemoveEmptyEntries))
                                    ip6Set.Add(a);
                            candidates[mac] = (known.Ip4, true, ip6Set, bridgePort, [known.Ip4]);
                            // Pre-populate hostname from the router's ARP entry
                            if (known.Hostname != null)
                                bridgeHostnames[mac.ToUpperInvariant()] = known.Hostname;
                        }
                        // If IP is completely unknown skip for now (no IP → can't store in ArpEntry)
                    }
                }
                catch (Exception ex)
                {
                    logger.LogDebug(ex, "Device {Name}: bridge host table not available", device.Name);
                }
            }

            var seenMacs = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

            foreach (var (mac, (ip4, ip4Complete, ip6s, iface, allIp4s)) in candidates)
            {
                // Primary IP: prefer IPv4; fall back to non-link-local IPv6 if that's all we have
                var primaryIp = ip4 ?? ip6s.FirstOrDefault();
                if (primaryIp == null) continue;

                var macUpper = mac.ToUpperInvariant();
                seenMacs.Add(macUpper);
                var ip6Csv = ip6s.Count > 0 ? string.Join(",", ip6s) : null;

                // Track secondary IPv4 addresses (all IPs except the primary) for this MAC.
                // These are used during client sync to attribute connection-tracking traffic
                // from secondary IPs back to the real ARP client.
                if (allIp4s.Count > 1)
                {
                    var secondary = new HashSet<string>(allIp4s, StringComparer.OrdinalIgnoreCase);
                    if (primaryIp != null) secondary.Remove(primaryIp);
                    if (secondary.Count > 0)
                        secondaryIpsByMac[macUpper] = secondary;
                }

                if (existing.TryGetValue(macUpper, out var entry))
                {
                    entry.IpAddress = primaryIp ?? string.Empty;
                    entry.Ipv6Address = ip6Csv;
                    // Prefer interface info from routers over switches
                    if (device.DeviceType == DeviceType.RouterOsRouter || entry.Interface == null)
                        entry.Interface = iface;
                    entry.IsComplete = ip4 != null ? ip4Complete : false;
                    entry.LastSeenAt = now;
                    if (entry.Hostname == null && bridgeHostnames.TryGetValue(macUpper, out var bh))
                        entry.Hostname = bh;
                }
                else
                {
                    bridgeHostnames.TryGetValue(macUpper, out var bh2);
                    var newEntry = new ArpEntry
                    {
                        DeviceId = device.Id,
                        IpAddress = primaryIp ?? string.Empty,
                        Ipv6Address = ip6Csv,
                        MacAddress = mac,
                        Interface = iface,
                        IsComplete = ip4 != null ? ip4Complete : false,
                        LastSeenAt = now,
                        Hostname = bh2,
                    };
                    db.ArpEntries.Add(newEntry);
                    existing[macUpper] = newEntry;
                }
            }

            // Mark stale entries (not seen this poll) as offline rather than deleting them.
            // This preserves history and lets the UI show them as disconnected.
            foreach (var kv in existing)
            {
                if (!seenMacs.Contains(kv.Key))
                    kv.Value.IsComplete = false;
            }

            logger.LogDebug("Device {Name}: {Count} ARP/ND entries ({V6} with IPv6)",
                device.Name, seenMacs.Count, candidates.Count(c => c.Value.Ip6s.Count > 0));
        }
        catch (Exception ex)
        {
            logger.LogWarning(ex, "Failed to fetch ARP table from {Name}", device.Name);
        }
        return secondaryIpsByMac;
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

    // ========== DNS Cache → IP→Domain Reverse Map ==========

    private async Task PollDnsCacheAsync(RouterOsClient client, CancellationToken ct)
    {
        var countBefore = _dnsReverseMap.Count;
        try
        {
            var entries = await client.ExecuteAsync("/ip/dns/cache/print", ct);
            foreach (var entry in entries)
            {
                entry.TryGetValue("name", out var name);
                entry.TryGetValue("type", out var type);
                // RouterOS v7 uses "data" for the resolved IP; v6 used "address"
                entry.TryGetValue("data", out var data);
                entry.TryGetValue("address", out var address);

                if (name == null) continue;
                var resolvedIp = data ?? address;
                if (resolvedIp == null) continue;
                if (type != null && type != "A" && type != "AAAA") continue;

                // Store IP → domain (most recent wins); always lowercase
                _dnsReverseMap[resolvedIp] = name.ToLowerInvariant();
            }
            logger.LogDebug("DNS cache: {Entries} entries from RouterOS, {Total} total IP→domain mappings (+{New})",
                entries.Count, _dnsReverseMap.Count, _dnsReverseMap.Count - countBefore);
        }
        catch (Exception ex)
        {
            logger.LogDebug(ex, "Failed to poll DNS cache (non-critical)");
        }

        // Also ingest static DNS entries — these cover hosts with no DHCP lease
        // (e.g. servers/VMs with static IPs that are manually registered in RouterOS DNS)
        try
        {
            var staticEntries = await client.ExecuteAsync("/ip/dns/static/print", ct);
            foreach (var entry in staticEntries)
            {
                entry.TryGetValue("name", out var name);
                entry.TryGetValue("type", out var type);
                // RouterOS v7 uses "data" for the resolved IP; v6 used "address"
                entry.TryGetValue("data", out var data);
                entry.TryGetValue("address", out var address);

                if (name == null) continue;
                var resolvedIp = data ?? address;
                if (resolvedIp == null) continue;
                if (type != null && type != "A" && type != "AAAA") continue;

                // Static entries take precedence over cached lookups; always lowercase
                _dnsReverseMap[resolvedIp] = name.ToLowerInvariant();
            }
        }
        catch (Exception ex)
        {
            logger.LogDebug(ex, "Failed to poll static DNS entries (non-critical)");
        }
    }

    // ========== Connection Tracking → Traffic + Geo + Per-Client Bytes ==========

    private async Task<(Dictionary<string, (long TxBytes, long RxBytes)>, List<(byte[] Network, int Prefix)>, (long TxBytes, long RxBytes))> PollConnectionsWithClientBytesAsync(
        RouterOsClient client, AppDbContext db, Device device, HashSet<string> lanInterfaces, HashSet<string> routerOwnIps, CancellationToken ct)
    {
        var perClientBytes = new Dictionary<string, (long TxBytes, long RxBytes)>(StringComparer.OrdinalIgnoreCase);
        List<(byte[] Network, int Prefix)> localSubnets = [];
        long routerTxBytes = 0, routerRxBytes = 0;

        // Switches don't perform IP routing — their firewall connection table is empty or
        // reflects only management traffic. Skip connection tracking entirely for switches
        // so they don't pollute geo/app traffic data or the live map view.
        if (device.DeviceType == DeviceType.RouterOsSwitch)
        {
            localSubnets = await FetchLocalSubnetsAsync(client, lanInterfaces, ct);
            return (perClientBytes, localSubnets, (routerTxBytes, routerRxBytes));
        }

        try
        {
            var connections = await client.ExecuteAsync("/ip/firewall/connection/print", ct);

            // Also collect IPv6 connections; graceful no-op if IPv6 is disabled
            List<Dictionary<string, string>> connections6 = [];
            try { connections6 = await client.ExecuteAsync("/ipv6/firewall/connection/print", ct); }
            catch { /* IPv6 not enabled */ }

            // Merge both tables — processing is identical; addresses are just wider
            var allConnections = connections.Concat(connections6).ToList();

            // Fetch subnets only from LAN interfaces so we can identify local clients
            // without picking up ISP/carrier/VPN-side addresses.
            localSubnets = await FetchLocalSubnetsAsync(client, lanInterfaces, ct);
            logger.LogDebug("Device {Name}: fetched {Count} local subnets (LAN only)", device.Name, localSubnets.Count);

            var now = DateTime.UtcNow;
            var bucketTime = new DateTime(now.Year, now.Month, now.Day, now.Hour, 0, 0, DateTimeKind.Utc);
            var deviceKey = device.Id.ToString();

            // Build a snapshot of current cumulative bytes keyed by connection identifier
            // and compute per-app / per-geo / per-client aggregates from DELTAS only
            var trafficAgg = new Dictionary<(string App, string? SourceIp, string? DstDomain), (string Protocol, int Port, string? DstIp, string? DstDomain, string? DstAsn, long TxBytes, long RxBytes, bool IsRouterOwn)>();
            var geoAgg = new Dictionary<string, (string? CountryName, long TxBytes, long RxBytes, long Count)>();

            // Debug: log first connection's raw fields to diagnose classification
            if (allConnections.Count > 0)
            {
                var sample = allConnections[0];
                var keys = string.Join(", ", sample.Select(kv => $"{kv.Key}={kv.Value}"));
                logger.LogDebug("Connection sample: {Keys}", keys);
            }

            int skippedNoProto = 0, skippedSrcNotLocal = 0;
            foreach (var conn in allConnections)
            {
                conn.TryGetValue("protocol", out var protocol);
                conn.TryGetValue("src-address", out var srcAddrRaw);
                conn.TryGetValue("dst-address", out var dstAddrRaw);
                conn.TryGetValue("dst-port", out var dstPortStr);
                conn.TryGetValue("src-port", out var srcPortStr);
                conn.TryGetValue("orig-bytes", out var origBytesStr);
                conn.TryGetValue("repl-bytes", out var replBytesStr);
                conn.TryGetValue("orig-fasttrack-bytes", out var origFtStr);
                conn.TryGetValue("repl-fasttrack-bytes", out var replFtStr);
                conn.TryGetValue("reply-src-address", out var replySrcAddrRaw);

                // Require src-address + dst-address: real connection entries always have both.
                // DNS cache/static entries (which can contaminate the stream after a desync)
                // only have "name", "data", "type" — they are safely dropped here.
                if (srcAddrRaw == null || dstAddrRaw == null)
                {
                    skippedNoProto++;
                    if (skippedNoProto == 1)
                        logger.LogDebug("Device {Name}: first skipped conn fields: {Fields}", device.Name,
                            string.Join(", ", conn.Select(kv => $"{kv.Key}={kv.Value}")));
                    continue;
                }

                // protocol may be absent for DNAT-tracked connections on some RouterOS versions;
                // default to "tcp" so port-based classification still works.
                var proto = protocol ?? "tcp";

                // src-address arrives as "IP:PORT" (e.g. "10.0.0.5:54321") — strip the port.
                // Only accept the source if it falls within one of the router's own
                // directly-connected interface subnets (avoids transit/VPN IPs as clients).
                var (srcIp, _) = ParseAddress(srcAddrRaw);
                if (srcIp == null) continue;
                var srcIsLocal = IsInLocalSubnet(srcIp, localSubnets);
                var srcIsRouter = routerOwnIps.Contains(srcIp);

                // Check for DSTNAT: source is external but reply-src-address (the real
                // destination after NAT) is a local server. This handles port-forwarded
                // connections where internet traffic is forwarded to a local host.
                string? dstNatLocalIp = null;
                if (!srcIsLocal && !srcIsRouter && replySrcAddrRaw != null)
                {
                    var (replySrcIp, _) = ParseAddress(replySrcAddrRaw);
                    if (replySrcIp != null && IsInLocalSubnet(replySrcIp, localSubnets))
                        dstNatLocalIp = replySrcIp;
                }
                if (!srcIsLocal && !srcIsRouter && dstNatLocalIp == null) { skippedSrcNotLocal++; continue; }

                var isDstNat = dstNatLocalIp != null;

                long.TryParse(origBytesStr ?? "0", out var origBytes);
                long.TryParse(replBytesStr ?? "0", out var replBytes);
                long.TryParse(origFtStr ?? "0", out var origFtBytes);
                long.TryParse(replFtStr ?? "0", out var replFtBytes);

                // RouterOS v7: orig-bytes / repl-bytes already include fast-tracked bytes;
                // the fasttrack fields show what portion was fast-tracked, NOT additional bytes.
                // Only sum them if a firmware variant reports them separately (ft > bytes).
                var totalTx = origFtBytes <= origBytes ? origBytes : origBytes + origFtBytes;
                var totalRx = replFtBytes <= replBytes ? replBytes : replBytes + replFtBytes;

                // For DSTNAT: orig-bytes = external→server (RX for local server),
                // repl-bytes = server→external (TX for local server). Swap perspective.
                if (isDstNat) (totalTx, totalRx) = (totalRx, totalTx);

                // Port comes as a separate field in RouterOS API
                int? dstPort = int.TryParse(dstPortStr, out var dp) ? dp : null;
                var dstIp = dstAddrRaw;
                // Also try ParseAddress as fallback for "IP:PORT" format
                if (dstPort == null)
                {
                    var (parsedIp, parsedPort) = ParseAddress(dstAddrRaw);
                    dstIp = parsedIp;
                    dstPort = parsedPort;
                }
                if (dstIp == null) continue;

                // Build a unique key for this connection to track deltas
                var connKey = $"{deviceKey}:{srcAddrRaw}:{srcPortStr}:{dstAddrRaw}:{dstPortStr}:{proto}";
                var prevTotal = _prevConnectionBytes.GetValueOrDefault(connKey, 0L);
                var currentTotal = totalTx + totalRx;
                _prevConnectionBytes[connKey] = currentTotal;

                // Delta = new bytes since last poll for this connection
                var deltaTx = prevTotal == 0 ? 0 : (totalTx + totalRx > prevTotal ? totalTx + totalRx - prevTotal : 0);
                // Split delta proportionally between TX and RX
                long deltaForTx = 0, deltaForRx = 0;
                if (deltaTx > 0 && (totalTx + totalRx) > 0)
                {
                    var ratio = (double)totalTx / (totalTx + totalRx);
                    deltaForTx = (long)(deltaTx * ratio);
                    deltaForRx = deltaTx - deltaForTx;
                }

                // Skip if no new bytes (connection was already tracked)
                if (deltaForTx == 0 && deltaForRx == 0) continue;

                // Determine effective client and peer IPs:
                // - Normal outbound: client = src (local), peer = dst (external)
                // - DSTNAT inbound: client = reply-src (local server), peer = src (external)
                var clientIp = isDstNat ? dstNatLocalIp! : srcIp;
                var peerIp = isDstNat ? srcIp : dstIp;

                // Router's own IPs: track bytes for the device client entry.
                // Traffic entries are still stored (so client detail shows app breakdown)
                // but flagged as router-originated so theyre excluded from the global
                // application summary and geo/map views to avoid double-counting VPN/NAT.
                var isRouterOwn = routerOwnIps.Contains(clientIp);
                if (isRouterOwn)
                {
                    routerTxBytes += deltaForTx;
                    routerRxBytes += deltaForRx;
                }

                // Accumulate DELTA bytes per client IP for this poll interval.
                // Using deltas (not cumulative) avoids the startup spike where prev=0 and
                // cumulative bytes from long-lived connections inflate the rate enormously.
                // Skip for router-own traffic — those bytes are tracked via routerOwnBytes.
                if (!isRouterOwn)
                {
                    if (!perClientBytes.TryGetValue(clientIp, out var existing))
                        perClientBytes[clientIp] = (deltaForTx, deltaForRx);
                    else
                        perClientBytes[clientIp] = (existing.TxBytes + deltaForTx, existing.RxBytes + deltaForRx);
                }

                // Classify application — use peer IP for geo (for DSTNAT this is the external source)
                var app = ApplicationClassifier.Classify(proto, dstPort, peerIp);
                var geo = geoIp.Lookup(peerIp);
                if (geo != null)
                    app = ApplicationClassifier.RefineByAsn(app, geo.AsName, geo.AsDomain);

                // Resolve peer domain from DNS cache, or try reverse DNS
                if (!_dnsReverseMap.TryGetValue(peerIp, out var dstDomain))
                {
                    // Try async reverse DNS for IPs not in RouterOS cache
                    if (!_ptrAttempted.ContainsKey(peerIp))
                    {
                        _ptrAttempted[peerIp] = true;
                        try
                        {
                            var hostEntry = await System.Net.Dns.GetHostEntryAsync(peerIp);
                            if (hostEntry.HostName != peerIp)
                            {
                                var resolved = hostEntry.HostName.ToLowerInvariant();
                                _dnsReverseMap[peerIp] = resolved;
                                dstDomain = resolved;
                            }
                        }
                        catch { /* PTR lookup failed — no domain */ }
                    }
                }

                // Further refine using resolved domain name (catches CDN-hosted services)
                app = ApplicationClassifier.RefineByDomain(app, dstDomain, geo?.AsDomain);

                var dstAsn = geo?.AsName;

                // Aggregate DELTA traffic by app + client IP + destination domain
                var aggKey = (app, clientIp, dstDomain);
                if (!trafficAgg.TryGetValue(aggKey, out var existingTraffic))
                {
                    trafficAgg[aggKey] = (proto.ToUpperInvariant(), dstPort ?? 0, peerIp, dstDomain, dstAsn, deltaForTx, deltaForRx, isRouterOwn);
                }
                else
                {
                    trafficAgg[aggKey] = (existingTraffic.Protocol, existingTraffic.Port, existingTraffic.DstIp,
                        existingTraffic.DstDomain, existingTraffic.DstAsn ?? dstAsn,
                        existingTraffic.TxBytes + deltaForTx, existingTraffic.RxBytes + deltaForRx, existingTraffic.IsRouterOwn || isRouterOwn);
                }

                // Aggregate DELTA geo traffic — skip router-originated to avoid
                // double-counting VPN tunnels (client traffic already counted under the client)
                if (!isRouterOwn && geo != null && geo.CountryCode != "??")
                {
                    if (!geoAgg.TryGetValue(geo.CountryCode, out var geoEntry))
                    {
                        geoAgg[geo.CountryCode] = (geo.CountryName, deltaForTx, deltaForRx, 1);
                    }
                    else
                    {
                        geoAgg[geo.CountryCode] = (geoEntry.CountryName,
                            geoEntry.TxBytes + deltaForTx, geoEntry.RxBytes + deltaForRx, geoEntry.Count + 1);
                    }
                }
            }

            // Clean up stale connection keys (connections that have closed)
            var activeKeys = new HashSet<string>();
            foreach (var conn in allConnections)
            {
                conn.TryGetValue("protocol", out var p);
                conn.TryGetValue("src-address", out var s);
                conn.TryGetValue("dst-address", out var d);
                conn.TryGetValue("src-port", out var sp);
                conn.TryGetValue("dst-port", out var dpp);
                if (s != null && d != null)
                    activeKeys.Add($"{deviceKey}:{s}:{sp}:{d}:{dpp}:{p ?? "tcp"}");
            }
            var prefix = $"{deviceKey}:";
            foreach (var key in _prevConnectionBytes.Keys)
            {
                if (key.StartsWith(prefix) && !activeKeys.Contains(key))
                    _prevConnectionBytes.TryRemove(key, out _);
            }

            // Build live active-geo snapshot from current open connections
            var liveGeo = new Dictionary<string, (string? CountryName, long Count, long TxBytes, long RxBytes)>();
            foreach (var conn in allConnections)
            {
                conn.TryGetValue("dst-address", out var da);
                conn.TryGetValue("src-address", out var sa);
                conn.TryGetValue("reply-src-address", out var rsa);
                if (da == null) continue;

                // For DSTNAT connections (port forwarding): the dst-address is the router's
                // WAN IP, not a useful geo target. Use src-address (the external peer) instead.
                string geoTargetRaw = da;
                if (rsa != null && sa != null)
                {
                    var (rsaIp, _) = ParseAddress(rsa);
                    if (rsaIp != null && IsInLocalSubnet(rsaIp, localSubnets))
                        geoTargetRaw = sa;
                }

                var (geoIpAddr, _) = ParseAddress(geoTargetRaw);
                if (geoIpAddr == null) continue;
                var g = geoIp.Lookup(geoIpAddr);
                if (g == null || g.CountryCode == "??") continue;

                conn.TryGetValue("orig-bytes", out var ob);
                conn.TryGetValue("repl-bytes", out var rb);
                conn.TryGetValue("orig-fasttrack-bytes", out var ofb);
                conn.TryGetValue("repl-fasttrack-bytes", out var rfb);
                var tx = (long.TryParse(ob, out var obv) ? obv : 0) + (long.TryParse(ofb, out var ofbv) ? ofbv : 0);
                var rx = (long.TryParse(rb, out var rbv) ? rbv : 0) + (long.TryParse(rfb, out var rfbv) ? rfbv : 0);

                if (liveGeo.TryGetValue(g.CountryCode, out var e))
                    liveGeo[g.CountryCode] = (e.CountryName ?? g.CountryName, e.Count + 1, e.TxBytes + tx, e.RxBytes + rx);
                else
                    liveGeo[g.CountryCode] = (g.CountryName, 1, tx, rx);
            }
            _activeGeoCountries = liveGeo
                .Select(kv => new ActiveGeoCountryDto(kv.Key, kv.Value.CountryName, kv.Value.Count, kv.Value.TxBytes, kv.Value.RxBytes))
                .OrderByDescending(c => c.TxBytes + c.RxBytes)
                .ToList();

            // --- Second-pass reclassification ---
            // After processing all connections, _dnsReverseMap is more complete
            // (PTR lookups from this cycle and DNS cache entries updated by other connections).
            // Two cases are handled:
            //   1) Entries still in "refinable" categories where domain is now available
            //   2) Entries where the DNS map now shows a DIFFERENT domain than what was used
            //      (shared CDN IPs: same IP served different domains across connections)
            var reclassified = new Dictionary<(string App, string? SrcIp, string? Domain),
                (string Protocol, int Port, string? DstIp, string? DstDomain, string? DstAsn, long TxBytes, long RxBytes, bool IsRouterOwn)>();
            var keysToRemove = new List<(string App, string? SrcIp, string? Domain)>();

            foreach (var (key, data) in trafficAgg)
            {
                var (app, srcIp, domain) = key;
                string? newDomain = null;

                // Check if the DNS map now has a (possibly different) domain for this IP
                if (data.DstIp != null && _dnsReverseMap.TryGetValue(data.DstIp, out var latestDomain))
                    newDomain = latestDomain;

                // Use original domain if DNS map hasn't changed
                newDomain ??= domain;

                if (newDomain == null) continue; // no domain at all → can't refine

                var geo = data.DstIp != null ? geoIp.Lookup(data.DstIp) : null;

                // If the domain changed (shared IP overwrite), reclassify from scratch
                if (newDomain != domain && domain != null)
                {
                    var freshApp = ApplicationClassifier.Classify(data.Protocol, data.Port, data.DstIp);
                    if (geo != null)
                        freshApp = ApplicationClassifier.RefineByAsn(freshApp, geo.AsName, geo.AsDomain);
                    freshApp = ApplicationClassifier.RefineByDomain(freshApp, newDomain, geo?.AsDomain);

                    if (freshApp != app || newDomain != domain)
                    {
                        keysToRemove.Add(key);
                        var newKey = (freshApp, srcIp, newDomain);
                        var newData = (data.Protocol, data.Port, data.DstIp, newDomain, data.DstAsn, data.TxBytes, data.RxBytes, data.IsRouterOwn);
                        if (reclassified.TryGetValue(newKey, out var ex))
                            reclassified[newKey] = (ex.Protocol, ex.Port, ex.DstIp, ex.DstDomain, ex.DstAsn ?? newData.DstAsn,
                                ex.TxBytes + newData.TxBytes, ex.RxBytes + newData.RxBytes, ex.IsRouterOwn || newData.IsRouterOwn);
                        else
                            reclassified[newKey] = newData;
                    }
                    continue;
                }

                // Otherwise try to refine entries still in refinable categories
                var refined = ApplicationClassifier.RefineByDomain(app, newDomain, geo?.AsDomain);
                if (refined == app && newDomain == domain) continue; // no change

                keysToRemove.Add(key);
                var rKey = (refined, srcIp, newDomain);
                var rData = (data.Protocol, data.Port, data.DstIp, newDomain, data.DstAsn, data.TxBytes, data.RxBytes, data.IsRouterOwn);
                if (reclassified.TryGetValue(rKey, out var existing))
                    reclassified[rKey] = (existing.Protocol, existing.Port, existing.DstIp, existing.DstDomain,
                        existing.DstAsn ?? rData.DstAsn, existing.TxBytes + rData.TxBytes, existing.RxBytes + rData.RxBytes, existing.IsRouterOwn || rData.IsRouterOwn);
                else
                    reclassified[rKey] = rData;
            }

            foreach (var key in keysToRemove) trafficAgg.Remove(key);
            foreach (var (key, data) in reclassified) trafficAgg[key] = data;

            if (keysToRemove.Count > 0)
                logger.LogDebug("Second-pass reclassification: {Count} entries refined", keysToRemove.Count);

            // Save delta traffic entries (only non-zero)
            foreach (var ((app, sourceIp, _), data) in trafficAgg)
            {
                if (data.TxBytes == 0 && data.RxBytes == 0) continue;
                db.TrafficEntries.Add(new TrafficEntry
                {
                    DeviceId = device.Id,
                    Timestamp = now,
                    Application = app.Length > 100 ? app[..100] : app,
                    Protocol = data.Protocol.Length > 10 ? data.Protocol[..10] : data.Protocol,
                    Port = data.Port,
                    TxBytes = data.TxBytes,
                    RxBytes = data.RxBytes,
                    SourceIp = sourceIp,
                    DestinationIp = data.DstIp,
                    DestinationDomain = data.DstDomain?.Length > 255 ? data.DstDomain[..255] : data.DstDomain,
                    DestinationAsn = data.DstAsn?.Length > 200 ? data.DstAsn[..200] : data.DstAsn,
                    DestinationCountry = geoIp.Lookup(data.DstIp ?? "")?.CountryCode,
                    IsRouterOriginated = data.IsRouterOwn
                });
            }

            // Upsert DELTA geo traffic summaries (hourly buckets)
            foreach (var (countryCode, data) in geoAgg)
            {
                if (data.TxBytes == 0 && data.RxBytes == 0) continue;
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

            logger.LogDebug("Device {Name}: {Conn} connections (IPv4+IPv6) → {Apps} apps, {Countries} countries, {Clients} client IPs, router own={RouterTx}/{RouterRx} (skipped: {NoProto} no-proto, {NotLocal} src-not-local)",
                device.Name, allConnections.Count, trafficAgg.Count, geoAgg.Count, perClientBytes.Count, routerTxBytes, routerRxBytes, skippedNoProto, skippedSrcNotLocal);
        }
        catch (Exception ex)
        {
            logger.LogWarning(ex, "Failed to fetch connection tracking from {Name}", device.Name);
        }

        return (perClientBytes, localSubnets, (routerTxBytes, routerRxBytes));
    }

    // ========== Sync Mikrotik Clients → unified Client table ==========

    private async Task SyncMikrotikClientsAsync(
        AppDbContext db, Device device,
        Dictionary<string, string> dhcpHostnames,
        Dictionary<string, (long TxBytes, long RxBytes)> perClientBytes,
        List<(byte[] Network, int Prefix)> localSubnets,
        (long TxBytes, long RxBytes) routerOwnBytes,
        HashSet<string> routerOwnIps,
        Dictionary<string, HashSet<string>> secondaryIpsByMac,
        double elapsedSeconds,
        CancellationToken ct)
    {
        try
        {
            var arpEntries = await db.ArpEntries
                .Where(a => a.DeviceId == device.Id)
                .ToListAsync(ct);

            // Build a set of MAC addresses currently in ARP to determine connected status
            // Only include entries with complete ARP resolution — "failed"/"incomplete" entries
            // (IsComplete=false) should NOT count as connected.
            var arpMacs = new HashSet<string>(
                arpEntries.Where(a => a.IsComplete).Select(a => a.MacAddress.ToUpperInvariant()),
                StringComparer.OrdinalIgnoreCase);

            // Load existing clients by MAC
            var existingClients = await db.Clients.ToDictionaryAsync(c => c.MacAddress.ToUpperInvariant(), ct);
            var now = DateTime.UtcNow;

            // Track which IPs were serviced via ARP so we can handle the rest from connection data.
            // Pre-register IPs from ALL ARP entries (including incomplete/stale ones) to prevent
            // connection-tracking from creating synthetic duplicates for IPs that already have
            // a real client record. Incomplete entries won't mark the client as connected, but
            // they DO claim the IP to avoid duplicates.
            var arpKnownIps = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var arp in arpEntries)
            {
                if (arp.IpAddress != null) arpKnownIps.Add(arp.IpAddress);
                if (arp.Ipv6Address != null)
                    foreach (var ip6 in arp.Ipv6Address.Split(',', StringSplitOptions.RemoveEmptyEntries))
                        arpKnownIps.Add(ip6);
                // Also register secondary IPs for this MAC to prevent synthetic duplicates
                var macKey = arp.MacAddress.ToUpperInvariant();
                if (secondaryIpsByMac.TryGetValue(macKey, out var secIps))
                    foreach (var secIp in secIps)
                        arpKnownIps.Add(secIp);
            }

            foreach (var arp in arpEntries)
            {
                // Skip incomplete/failed ARP entries — these are stale entries for devices
                // that have disconnected. Only complete entries count as "connected".
                if (!arp.IsComplete) continue;

                var macUpper = arp.MacAddress.ToUpperInvariant();
                var hostname = arp.Hostname;
                if (hostname == null && dhcpHostnames.TryGetValue(macUpper, out var dhcpName))
                    hostname = dhcpName;
                // Fall back to router DNS cache / static entries (covers static-IP hosts like PVE)
                if (hostname == null && arp.IpAddress != null && _dnsReverseMap.TryGetValue(arp.IpAddress, out var dnsName))
                    hostname = dnsName;
                // Check all IPv6 addresses for DNS reverse entries
                var arpIp6s = arp.Ipv6Address?.Split(',', StringSplitOptions.RemoveEmptyEntries) ?? [];
                if (hostname == null)
                {
                    foreach (var ip6 in arpIp6s)
                        if (_dnsReverseMap.TryGetValue(ip6, out var dnsName6)) { hostname = dnsName6; break; }
                }

                if (arp.IpAddress != null) arpKnownIps.Add(arp.IpAddress);
                foreach (var ip6 in arpIp6s) arpKnownIps.Add(ip6);

                // Also register secondary IPv4 addresses for this MAC (if any) so they
                // don't create spurious synthetic clients from connection-tracking fallback.
                if (secondaryIpsByMac.TryGetValue(macUpper, out var secIps))
                    foreach (var secIp in secIps)
                        arpKnownIps.Add(secIp);

                // Per-client bandwidth: sum IPv4 + all IPv6 + secondary IPv4 traffic so nothing is missed
                perClientBytes.TryGetValue(arp.IpAddress ?? "", out var ipv4Bytes);
                var clientBytes = ipv4Bytes;
                foreach (var ip6 in arpIp6s)
                    if (perClientBytes.TryGetValue(ip6, out var ipv6Bytes))
                        clientBytes = (clientBytes.TxBytes + ipv6Bytes.TxBytes, clientBytes.RxBytes + ipv6Bytes.RxBytes);
                if (secIps != null)
                    foreach (var secIp in secIps)
                        if (perClientBytes.TryGetValue(secIp, out var secBytes))
                            clientBytes = (clientBytes.TxBytes + secBytes.TxBytes, clientBytes.RxBytes + secBytes.RxBytes);

                // If a synthetic client exists for this IP (from connection-tracking fallback),
                // merge its accumulated bytes into the real ARP client and remove it.
                if (arp.IpAddress != null)
                {
                    var synMac = SyntheticMacFromIp(arp.IpAddress).ToUpperInvariant();
                    if (synMac != macUpper && existingClients.TryGetValue(synMac, out var synClient))
                    {
                        clientBytes = (clientBytes.TxBytes + synClient.TxBytes, clientBytes.RxBytes + synClient.RxBytes);
                        db.Clients.Remove(synClient);
                        existingClients.Remove(synMac);
                    }
                }
                // Also merge synthetic clients created for secondary IPs
                if (secIps != null)
                {
                    foreach (var secIp in secIps)
                    {
                        var synMac2 = SyntheticMacFromIp(secIp).ToUpperInvariant();
                        if (synMac2 != macUpper && existingClients.TryGetValue(synMac2, out var synClient2))
                        {
                            clientBytes = (clientBytes.TxBytes + synClient2.TxBytes, clientBytes.RxBytes + synClient2.RxBytes);
                            db.Clients.Remove(synClient2);
                            existingClients.Remove(synMac2);
                        }
                    }
                }

                if (existingClients.TryGetValue(macUpper, out var client))
                {
                    // Update existing
                    if (arp.IpAddress != null) client.IpAddress = arp.IpAddress;
                    client.Ipv6Address = arp.Ipv6Address;
                    if (hostname != null) client.Hostname = hostname;
                    // Prefer interface info from routers over switches
                    if (device.DeviceType == DeviceType.RouterOsRouter || client.Interface == null)
                        client.Interface = arp.Interface;

                    // Client is in ARP table → connected
                    client.IsConnected = true;
                    client.LastSeenAt = now;

                    // Calculate rate (bytes/sec) directly from interval delta bytes.
                    if (clientBytes.TxBytes > 0 || clientBytes.RxBytes > 0)
                    {
                        client.TxRate = (long)(clientBytes.TxBytes / elapsedSeconds);
                        client.RxRate = (long)(clientBytes.RxBytes / elapsedSeconds);
                        client.TxBytes += clientBytes.TxBytes;
                        client.RxBytes += clientBytes.RxBytes;
                    }
                    else
                    {
                        client.TxRate = 0;
                        client.RxRate = 0;
                    }

                    // Update source
                    if (client.Source == "UniFi") client.Source = "Multiple";
                    else if (client.Source != "Multiple") client.Source = "Mikrotik";

                    // Vendor lookup if missing
                    client.MacVendor ??= macVendor.Lookup(arp.MacAddress);
                }
                else
                {
                    var newClient = new Client
                    {
                        MacAddress = arp.MacAddress,
                        IpAddress = arp.IpAddress,
                        Ipv6Address = arp.Ipv6Address,
                        Hostname = hostname,
                        Interface = arp.Interface,
                        Source = "Mikrotik",
                        MacVendor = macVendor.Lookup(arp.MacAddress),
                        IsConnected = true,
                        TxBytes = clientBytes.TxBytes,
                        RxBytes = clientBytes.RxBytes,
                        PrevTxBytes = clientBytes.TxBytes,
                        PrevRxBytes = clientBytes.RxBytes,
                        FirstSeenAt = now,
                        LastSeenAt = now
                    };
                    db.Clients.Add(newClient);
                    existingClients[macUpper] = newClient;
                }
            }

            // --- Fallback: create clients from connection-tracking data for IPs with no ARP entry ---
            // This handles cloud/L3-routed devices where the router has no ARP table for connected VMs.
            // Only include IPs that fall within the router's actual interface subnets.
            foreach (var (ip, (txBytes, rxBytes)) in perClientBytes)
            {
                if (arpKnownIps.Contains(ip)) continue; // already handled above
                if (!IsInLocalSubnet(ip, localSubnets)) continue; // skip IPs outside router's interface subnets

                // Generate a stable synthetic MAC from the IP so we can track this client across polls
                var synMac = SyntheticMacFromIp(ip);
                var macUpper = synMac.ToUpperInvariant();
                _dnsReverseMap.TryGetValue(ip, out var hostname);

                if (existingClients.TryGetValue(macUpper, out var client))
                {
                    client.IpAddress = ip;
                    if (hostname != null) client.Hostname = hostname;

                    client.IsConnected = true;
                    client.LastSeenAt = now;

                    if (txBytes > 0 || rxBytes > 0)
                    {
                        client.TxRate = (long)(txBytes / elapsedSeconds);
                        client.RxRate = (long)(rxBytes / elapsedSeconds);
                        client.TxBytes += txBytes;
                        client.RxBytes += rxBytes;
                    }
                    else
                    {
                        client.TxRate = 0;
                        client.RxRate = 0;
                    }

                    if (client.Source == "UniFi") client.Source = "Multiple";
                    else if (client.Source != "Multiple") client.Source = "Mikrotik";
                }
                else
                {
                    var newClient = new Client
                    {
                        MacAddress = synMac,
                        IpAddress = ip,
                        Hostname = hostname,
                        Source = "Mikrotik",
                        IsConnected = true,
                        TxBytes = txBytes,
                        RxBytes = rxBytes,
                        TxRate = (long)(txBytes / elapsedSeconds),
                        RxRate = (long)(rxBytes / elapsedSeconds),
                        FirstSeenAt = now,
                        LastSeenAt = now
                    };
                    db.Clients.Add(newClient);
                    existingClients[macUpper] = newClient;
                }
            }

            // --- Router's own traffic: show as a client entry using the device's MAC and name ---
            if (routerOwnBytes.TxBytes > 0 || routerOwnBytes.RxBytes > 0)
            {
                // Separate IPv4 and IPv6 from the router's own IPs
                string? routerIp4 = null;
                var routerIp6s = new List<string>();
                foreach (var ip in routerOwnIps)
                {
                    if (System.Net.IPAddress.TryParse(ip, out var addr))
                    {
                        if (addr.AddressFamily == System.Net.Sockets.AddressFamily.InterNetwork)
                            routerIp4 ??= ip; // first IPv4
                        else
                            routerIp6s.Add(ip);
                    }
                }
                var routerIp6Csv = routerIp6s.Count > 0 ? string.Join(",", routerIp6s) : null;

                var routerMac = (device.MacAddress ?? $"02:FF:{device.Id.ToString()[..2]}:{device.Id.ToString()[2..4]}:{device.Id.ToString()[4..6]}:{device.Id.ToString()[6..8]}").ToUpperInvariant();
                if (existingClients.TryGetValue(routerMac, out var routerClient))
                {
                    routerClient.Hostname = device.Name;
                    routerClient.IpAddress = routerIp4;
                    routerClient.Ipv6Address = routerIp6Csv;
                    routerClient.TxRate = (long)(routerOwnBytes.TxBytes / elapsedSeconds);
                    routerClient.RxRate = (long)(routerOwnBytes.RxBytes / elapsedSeconds);
                    routerClient.TxBytes += routerOwnBytes.TxBytes;
                    routerClient.RxBytes += routerOwnBytes.RxBytes;
                    routerClient.IsConnected = true; // Router is always connected if we can poll it
                    routerClient.LastSeenAt = now;
                    routerClient.Icon ??= "router";
                    if (routerClient.Source == "UniFi") routerClient.Source = "Multiple";
                    else if (routerClient.Source != "Multiple") routerClient.Source = "Mikrotik";
                }
                else
                {
                    var newRouterClient = new Client
                    {
                        MacAddress = device.MacAddress ?? routerMac,
                        IpAddress = routerIp4,
                        Ipv6Address = routerIp6Csv,
                        Hostname = device.Name,
                        Icon = "router",
                        Source = "Mikrotik",
                        IsConnected = true, // Router is always connected if we can poll it
                        MacVendor = macVendor.Lookup(device.MacAddress ?? ""),
                        TxBytes = routerOwnBytes.TxBytes,
                        RxBytes = routerOwnBytes.RxBytes,
                        TxRate = (long)(routerOwnBytes.TxBytes / elapsedSeconds),
                        RxRate = (long)(routerOwnBytes.RxBytes / elapsedSeconds),
                        IsWired = true,
                        FirstSeenAt = now,
                        LastSeenAt = now
                    };
                    db.Clients.Add(newRouterClient);
                    existingClients[routerMac] = newRouterClient;
                }
            }
            else
            {
                // No router traffic this poll — zero rates but still connected
                var routerMacFallback = (device.MacAddress ?? $"02:FF:{device.Id.ToString()[..2]}:{device.Id.ToString()[2..4]}:{device.Id.ToString()[4..6]}:{device.Id.ToString()[6..8]}").ToUpperInvariant();
                if (existingClients.TryGetValue(routerMacFallback, out var idleRouter))
                {
                    idleRouter.TxRate = 0;
                    idleRouter.RxRate = 0;
                    idleRouter.IsConnected = true; // Router is always connected if we can poll it
                    idleRouter.LastSeenAt = now;
                }
            }

            // --- Mark Mikrotik-sourced clients NOT in ARP as disconnected and zero their rates ---
            // IMPORTANT: Only disconnect clients whose MAC has been seen by THIS device's ARP table,
            // not all clients globally. Otherwise, multi-device setups cause Device B to disconnect
            // clients that only exist on Device A's network, creating a constant connected/disconnected
            // flip every poll cycle.
            var handledMacs = new HashSet<string>(arpMacs, StringComparer.OrdinalIgnoreCase);
            // Add synthetic MACs from connection-tracking fallback
            foreach (var (ip, _) in perClientBytes)
                if (!arpKnownIps.Contains(ip) && IsInLocalSubnet(ip, localSubnets))
                    handledMacs.Add(SyntheticMacFromIp(ip).ToUpperInvariant());
            // Add the router's own MAC
            var routerMacForDisconnect = (device.MacAddress ?? $"02:FF:{device.Id.ToString()[..2]}:{device.Id.ToString()[2..4]}:{device.Id.ToString()[4..6]}:{device.Id.ToString()[6..8]}").ToUpperInvariant();
            handledMacs.Add(routerMacForDisconnect);

            // Build set of MACs this device has ever reported in ARP (current + historical)
            var deviceKnownMacs = new HashSet<string>(
                await db.ArpEntries
                    .Where(a => a.DeviceId == device.Id)
                    .Select(a => a.MacAddress.ToUpperInvariant())
                    .Distinct()
                    .ToListAsync(ct),
                StringComparer.OrdinalIgnoreCase);
            // Also include the router's own MAC and synthetic MACs
            deviceKnownMacs.Add(routerMacForDisconnect);
            foreach (var (ip, _) in perClientBytes)
                if (!arpKnownIps.Contains(ip) && IsInLocalSubnet(ip, localSubnets))
                    deviceKnownMacs.Add(SyntheticMacFromIp(ip).ToUpperInvariant());

            foreach (var (mac, existingClient) in existingClients)
            {
                if (handledMacs.Contains(mac)) continue; // already processed above
                if (!deviceKnownMacs.Contains(mac)) continue; // not this device's client — don't touch
                if (existingClient.Source != "Mikrotik" && existingClient.Source != "Multiple") continue; // don't touch pure-UniFi clients

                // For "Multiple" source clients, check if UniFi still reports them connected
                if (existingClient.Source == "Multiple" && _unifiConnectedMacs.Contains(mac))
                    continue; // UniFi still sees this client — keep it connected

                // Client was NOT in the current ARP table (and not in UniFi if Multiple).
                // Apply a 30-minute grace period before marking offline — RouterOS ARP entries
                // expire when a device is idle, well before it actually disconnects. Devices
                // such as secondary routers (Fritzbox) and APs that don't forward packets
                // through this router can disappear from ARP for extended periods while online.
                var offlineGrace = DateTime.UtcNow - TimeSpan.FromMinutes(30);
                if (existingClient.LastSeenAt < offlineGrace)
                    existingClient.IsConnected = false;
                // Always zero rates when not in ARP
                existingClient.TxRate = 0;
                existingClient.RxRate = 0;
            }

            // --- Clean up leftover synthetic duplicates ---
            // If a real ARP client and a synthetic client share the same IP, merge the synthetic
            // into the real one and remove the synthetic. This cleans up duplicates that were
            // created before the pre-registration fix above.
            var clientsByIp = new Dictionary<string, List<Client>>(StringComparer.OrdinalIgnoreCase);
            foreach (var (_, client) in existingClients)
            {
                if (client.IpAddress == null) continue;
                if (!clientsByIp.TryGetValue(client.IpAddress, out var list))
                {
                    list = new List<Client>();
                    clientsByIp[client.IpAddress] = list;
                }
                list.Add(client);
            }

            foreach (var (ip, clients) in clientsByIp)
            {
                if (clients.Count < 2) continue;
                // Prefer the real (non-synthetic) client — synthetic MACs start with "02:00:"
                var real = clients.FirstOrDefault(c => !c.MacAddress.StartsWith("02:00:", StringComparison.OrdinalIgnoreCase))
                           ?? clients.OrderByDescending(c => c.LastSeenAt).First();
                foreach (var dup in clients.Where(c => c != real))
                {
                    // Merge accumulated bytes
                    real.TxBytes += dup.TxBytes;
                    real.RxBytes += dup.RxBytes;
                    db.Clients.Remove(dup);
                    existingClients.Remove(dup.MacAddress.ToUpperInvariant());
                    logger.LogInformation("Merged duplicate synthetic client {SynMac} into {RealMac} for IP {Ip}",
                        dup.MacAddress, real.MacAddress, ip);
                }
            }

            // --- Track connect/disconnect sessions ---
            // Load open sessions (DisconnectedAt == null) for all clients in one query
            var openSessions = await db.ClientSessions
                .Where(s => s.DisconnectedAt == null)
                .ToDictionaryAsync(s => s.ClientId, ct);

            foreach (var (_, client) in existingClients)
            {
                if (client.Id == 0) continue; // newly added, not yet saved — session will start next poll

                var hasOpenSession = openSessions.TryGetValue(client.Id, out var session);

                if (client.IsConnected && !hasOpenSession)
                {
                    // Transition: disconnected → connected — open a new session
                    db.ClientSessions.Add(new ClientSession
                    {
                        ClientId = client.Id,
                        ConnectedAt = now,
                        IpAddress = client.IpAddress,
                        Interface = client.Interface,
                        Signal = client.Signal,
                        WifiChannel = client.WifiChannel
                    });
                }
                else if (client.IsConnected && hasOpenSession)
                {
                    // Still connected — accumulate session traffic from this poll's delta (IPv4 + all IPv6)
                    var macUp = client.MacAddress.ToUpperInvariant();
                    if (perClientBytes.TryGetValue(client.IpAddress ?? "", out var delta))
                    {
                        session!.TxBytes += delta.TxBytes;
                        session.RxBytes += delta.RxBytes;
                    }
                    // Also accumulate traffic from all IPv6 addresses
                    if (!string.IsNullOrEmpty(client.Ipv6Address))
                    {
                        foreach (var ip6 in client.Ipv6Address.Split(',', StringSplitOptions.RemoveEmptyEntries))
                        {
                            if (perClientBytes.TryGetValue(ip6, out var ipv6Delta))
                            {
                                session!.TxBytes += ipv6Delta.TxBytes;
                                session.RxBytes += ipv6Delta.RxBytes;
                            }
                        }
                    }
                    // Also check router's own traffic
                    if (macUp == routerMacForDisconnect)
                    {
                        session!.TxBytes += routerOwnBytes.TxBytes;
                        session.RxBytes += routerOwnBytes.RxBytes;
                    }
                }
                else if (!client.IsConnected && hasOpenSession)
                {
                    // Transition: connected → disconnected — close the session.
                    // Use LastSeenAt (when client was actually last in ARP) rather than now
                    // (when disconnect was detected after the grace period expired).
                    session!.DisconnectedAt = client.LastSeenAt;
                }
            }
        }
        catch (Exception ex)
        {
            logger.LogWarning(ex, "Failed to sync unified clients from {Name}", device.Name);
        }
    }

    // ========== Network Helpers ==========

    /// <summary>Fetches IP/mask pairs only from LAN interfaces to define "local" subnets.</summary>
    private static async Task<List<(byte[] Network, int Prefix)>> FetchLocalSubnetsAsync(RouterOsClient client, HashSet<string> lanInterfaces, CancellationToken ct)
    {
        var result = new List<(byte[], int)>();
        // IPv4 addresses
        try
        {
            var addresses = await client.ExecuteAsync("/ip/address/print", ct);
            foreach (var addr in addresses)
            {
                if (lanInterfaces.Count > 0 && addr.TryGetValue("interface", out var iface) && !lanInterfaces.Contains(iface)) continue;
                ParseAndAddSubnet(addr, result);
            }
        }
        catch { /* non-critical */ }

        // IPv6 addresses — graceful no-op if IPv6 is disabled
        try
        {
            var addresses6 = await client.ExecuteAsync("/ipv6/address/print", ct);
            foreach (var addr in addresses6)
            {
                if (lanInterfaces.Count > 0 && addr.TryGetValue("interface", out var iface) && !lanInterfaces.Contains(iface)) continue;
                ParseAndAddSubnet(addr, result);
            }
        }
        catch { /* IPv6 not enabled */ }

        return result;
    }

    /// <summary>
    /// Detects LAN interfaces. When the device has <see cref="Device.LanInterfaceList"/> set, those
    /// comma-separated RouterOS interface list names are used directly. Otherwise falls back to
    /// all interfaces with physical/infrastructure types (ether, bridge, vlan, bonding, slave)
    /// — excluding tunnels, VPN, pppoe, etc.
    /// </summary>
    private static readonly HashSet<string> LanInterfaceTypes = new(StringComparer.OrdinalIgnoreCase)
    {
        "ether", "bridge", "vlan", "bonding", "slave"
    };

    private async Task<HashSet<string>> FetchLanInterfacesAsync(RouterOsClient client, Device device, CancellationToken ct)
    {
        var lanIfaces = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        // Strategy 1: use per-device configured LAN interface list names (takes priority over auto-detect)
        if (!string.IsNullOrWhiteSpace(device.LanInterfaceList))
        {
            var configuredLists = device.LanInterfaceList
                .Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
            try
            {
                var listMembers = await client.ExecuteAsync("/interface/list/member/print", ct);
                foreach (var member in listMembers)
                {
                    if (!member.TryGetValue("list", out var list)) continue;
                    if (!configuredLists.Any(l => string.Equals(l, list, StringComparison.OrdinalIgnoreCase))) continue;
                    if (member.TryGetValue("interface", out var iface) && !string.IsNullOrWhiteSpace(iface))
                        lanIfaces.Add(iface);
                }
            }
            catch { /* interface lists may not exist */ }

            if (lanIfaces.Count > 0)
            {
                logger.LogDebug("LAN interfaces (from device config '{Lists}'): {Interfaces}",
                    device.LanInterfaceList, string.Join(", ", lanIfaces));
                return lanIfaces;
            }
            logger.LogWarning("Device {Name}: configured LAN list '{Lists}' resolved no interfaces — falling back to auto-detect",
                device.Name, device.LanInterfaceList);
        }

        // Strategy 2: fall back to physical/infrastructure interface types
        try
        {
            var interfaces = await client.ExecuteAsync("/interface/print", ct);
            foreach (var iface in interfaces)
            {
                if (!iface.TryGetValue("name", out var name)) continue;
                if (!iface.TryGetValue("type", out var type)) continue;
                if (iface.TryGetValue("disabled", out var disabled) && disabled == "true") continue;
                if (LanInterfaceTypes.Contains(type))
                    lanIfaces.Add(name);
            }
        }
        catch { /* non-critical */ }

        logger.LogDebug("LAN interfaces (auto-detect fallback): {Interfaces}", string.Join(", ", lanIfaces));
        return lanIfaces;
    }

    /// <summary>Collects all IP addresses assigned to the router's own interfaces.</summary>
    private static async Task<HashSet<string>> FetchRouterOwnIpsAsync(RouterOsClient client, CancellationToken ct)
    {
        var ownIps = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        try
        {
            var addresses = await client.ExecuteAsync("/ip/address/print", ct);
            foreach (var addr in addresses)
            {
                if (!addr.TryGetValue("address", out var cidr)) continue;
                var slash = cidr.IndexOf('/');
                var ip = slash > 0 ? cidr[..slash] : cidr;
                ownIps.Add(ip);
            }
        }
        catch { }

        try
        {
            var addresses6 = await client.ExecuteAsync("/ipv6/address/print", ct);
            foreach (var addr in addresses6)
            {
                if (!addr.TryGetValue("address", out var cidr)) continue;
                var slash = cidr.IndexOf('/');
                var ip = slash > 0 ? cidr[..slash] : cidr;
                ownIps.Add(ip);
            }
        }
        catch { }

        return ownIps;
    }

    private static void ParseAndAddSubnet(Dictionary<string, string> addr, List<(byte[], int)> result)
    {
        if (!addr.TryGetValue("address", out var cidr)) return;
        var slash = cidr.IndexOf('/');
        if (slash < 0) return;
        var ipPart = cidr[..slash];
        if (!int.TryParse(cidr[(slash + 1)..], out var prefix)) return;
        if (!System.Net.IPAddress.TryParse(ipPart, out var parsed)) return;
        // Mask the interface IP to get the network address
        var ipBytes = parsed.GetAddressBytes();
        var netBytes = (byte[])ipBytes.Clone();
        for (int i = 0; i < netBytes.Length; i++)
        {
            var bitsLeft = Math.Max(0, prefix - i * 8);
            var mask = bitsLeft >= 8 ? 0xFF : (bitsLeft == 0 ? 0x00 : (0xFF << (8 - bitsLeft)) & 0xFF);
            netBytes[i] &= (byte)mask;
        }
        result.Add((netBytes, prefix));
    }

    private static bool IsInLocalSubnet(string ip, List<(byte[] Network, int Prefix)> subnets)
    {
        if (!System.Net.IPAddress.TryParse(ip, out var addr)) return false;
        var ipBytes = addr.GetAddressBytes();
        foreach (var (netBytes, prefix) in subnets)
        {
            if (netBytes.Length != ipBytes.Length) continue;
            bool match = true;
            for (int i = 0; i < ipBytes.Length && match; i++)
            {
                var bitsLeft = Math.Max(0, prefix - i * 8);
                var mask = bitsLeft >= 8 ? 0xFF : (bitsLeft == 0 ? 0x00 : (0xFF << (8 - bitsLeft)) & 0xFF);
                match = (ipBytes[i] & mask) == (netBytes[i] & mask);
            }
            if (match) return true;
        }
        return false;
    }

    /// <summary>
    /// Generates a stable synthetic MAC address from an IP for devices with no ARP table.
    /// Uses the locally-administered unicast prefix 02:00 followed by the 4 IP octets.
    /// </summary>
    private static string SyntheticMacFromIp(string ip)
    {
        if (!System.Net.IPAddress.TryParse(ip, out var addr)) return "02:00:00:00:00:00";
        var b = addr.GetAddressBytes();
        if (b.Length == 4)
            return $"02:00:{b[0]:X2}:{b[1]:X2}:{b[2]:X2}:{b[3]:X2}";
        // IPv6: use first 6 bytes of the address
        return $"02:{b[0]:X2}:{b[1]:X2}:{b[2]:X2}:{b[3]:X2}:{b[4]:X2}";
    }

    private static bool IsPrivateIp(string ip)
    {
        if (!System.Net.IPAddress.TryParse(ip, out var addr)) return false;
        var bytes = addr.GetAddressBytes();
        if (bytes.Length == 4)
        {
            return bytes[0] == 10 ||
                   (bytes[0] == 172 && bytes[1] >= 16 && bytes[1] <= 31) ||
                   (bytes[0] == 192 && bytes[1] == 168);
        }
        if (bytes.Length == 16)
        {
            // ::1 loopback
            if (addr.Equals(System.Net.IPAddress.IPv6Loopback)) return true;
            // fc00::/7  — ULA (unique local, includes fd00::/8)
            if ((bytes[0] & 0xFE) == 0xFC) return true;
            // fe80::/10 — link-local
            if (bytes[0] == 0xFE && (bytes[1] & 0xC0) == 0x80) return true;
        }
        return false;
    }

    private static bool IsLinkLocalIp(string ip)
    {
        if (!System.Net.IPAddress.TryParse(ip, out var addr)) return false;
        var bytes = addr.GetAddressBytes();
        // IPv4 link-local: 169.254.0.0/16
        if (bytes.Length == 4) return bytes[0] == 169 && bytes[1] == 254;
        // IPv6 link-local: fe80::/10
        if (bytes.Length == 16) return bytes[0] == 0xFE && (bytes[1] & 0xC0) == 0x80;
        return false;
    }

    // ========== UniFi Polling ==========

    private async Task PollUnifiAsync(CancellationToken ct)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();

        var config = await db.UnifiConfigs.FirstOrDefaultAsync(ct);
        if (config is null || !config.Enabled || config.SiteName is null)
            return;

        var apiKey = credentials.Unprotect(config.EncryptedApiKey);

        try
        {
            // Fetch devices
            var apiDevices = await unifiApi.GetDevicesAsync(config.ApiHost, apiKey, config.SiteName, config.TrustSelfSignedCert);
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
                        var stats = await unifiApi.GetDeviceStatsAsync(config.ApiHost, apiKey, config.SiteName, d.Id, config.TrustSelfSignedCert);
                        if (stats?.UptimeSec != null)
                            uDevice.UptimeSeconds = stats.UptimeSec;
                    }
                    catch { /* stats are optional */ }
                }

                db.UnifiDevices.Add(uDevice);
            }

            // Fetch clients (list + detail for enrichment)
            var apiClients = await unifiApi.GetClientsAsync(config.ApiHost, apiKey, config.SiteName, config.TrustSelfSignedCert);
            var existingUnifiClients = await db.UnifiClients.Where(c => c.UnifiConfigId == config.Id).ToListAsync(ct);
            db.UnifiClients.RemoveRange(existingUnifiClients);

            // Load unified Client table for merging
            var unifiedClients = await db.Clients.ToDictionaryAsync(c => c.MacAddress.ToUpperInvariant(), ct);
            var now = DateTime.UtcNow;

            foreach (var c in apiClients)
            {
                var isWired = string.Equals(c.Type, "WIRED", StringComparison.OrdinalIgnoreCase);
                var mac = c.MacAddress ?? c.Id ?? "";

                db.UnifiClients.Add(new UnifiClient
                {
                    UnifiConfigId = config.Id,
                    Hostname = c.Name,
                    Ip = c.IpAddress,
                    Mac = mac,
                    IsWired = isWired,
                    LastSeenAt = now
                });

                // Fetch detail for WiFi/wired info and bandwidth
                UnifiApiService.ClientDetailApiModel? detail = null;
                if (c.Id is not null)
                {
                    try { detail = await unifiApi.GetClientDetailAsync(config.ApiHost, apiKey, config.SiteName, c.Id, config.TrustSelfSignedCert); }
                    catch { /* detail is optional */ }
                }

                // Sync to unified Client table
                var macUpper = mac.ToUpperInvariant();
                if (string.IsNullOrWhiteSpace(macUpper)) continue;

                if (unifiedClients.TryGetValue(macUpper, out var unified))
                {
                    // Update existing
                    if (c.IpAddress != null) unified.IpAddress = c.IpAddress;
                    // Set hostname from UniFi if the client doesn't already have one,
                    // or if this is a pure-UniFi client (Mikrotik DHCP names take priority for shared clients)
                    if (c.Name != null && (unified.Hostname == null || unified.Source == "UniFi"))
                        unified.Hostname = c.Name;
                    unified.IsWired = isWired;

                    // Only manage IsConnected / LastSeenAt for pure-UniFi clients.
                    // For Mikrotik or Multiple-source clients, let the Mikrotik poll
                    // handle status — otherwise parallel saves cause a race condition
                    // where LastSeenAt is freshly set but IsConnected is overwritten to false.
                    if (unified.Source == "UniFi" || unified.Source == null)
                    {
                        unified.IsConnected = true;
                        unified.LastSeenAt = now;
                    }

                    if (unified.Source == "Mikrotik") unified.Source = "Multiple";
                    else if (unified.Source != "Multiple") unified.Source = "UniFi";

                    unified.MacVendor ??= macVendor.Lookup(mac);

                    if (detail != null) ApplyUnifiDetail(unified, detail, isWired);
                }
                else
                {
                    var newClient = new Client
                    {
                        MacAddress = mac,
                        IpAddress = c.IpAddress,
                        Hostname = c.Name,
                        Source = "UniFi",
                        IsWired = isWired,
                        IsConnected = true,
                        MacVendor = macVendor.Lookup(mac),
                        FirstSeenAt = now,
                        LastSeenAt = now
                    };
                    if (detail != null) ApplyUnifiDetail(newClient, detail, isWired);
                    db.Clients.Add(newClient);
                    unifiedClients[macUpper] = newClient;
                }
            }

            // Enrich unified clients with names from UniFi devices (APs, switches, gateways)
            // These appear in Mikrotik ARP but not in UniFi's client list
            foreach (var d in apiDevices)
            {
                var devMac = (d.MacAddress ?? "").ToUpperInvariant();
                if (string.IsNullOrWhiteSpace(devMac) || d.Name == null) continue;
                if (unifiedClients.TryGetValue(devMac, out var devClient) && devClient.Hostname == null)
                    devClient.Hostname = d.Name;
            }

            // Build the set of MACs that UniFi reports as currently connected
            var currentUnifiMacs = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var c in apiClients)
            {
                var mac = (c.MacAddress ?? c.Id ?? "").ToUpperInvariant();
                if (!string.IsNullOrWhiteSpace(mac)) currentUnifiMacs.Add(mac);
            }
            _unifiConnectedMacs = currentUnifiMacs;

            // Mark pure-UniFi clients NOT in the current API response as disconnected
            foreach (var (mac, unified) in unifiedClients)
            {
                if (currentUnifiMacs.Contains(mac)) continue; // still connected per UniFi
                if (unified.Source != "UniFi") continue; // only touch pure-UniFi clients here
                unified.IsConnected = false;
                unified.TxRate = 0;
                unified.RxRate = 0;
            }

            // Fetch networks
            var apiNetworks = await unifiApi.GetNetworksAsync(config.ApiHost, apiKey, config.SiteName, config.TrustSelfSignedCert);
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

    // ========== Latency Polling ==========

    private async Task PollLatencyAsync(CancellationToken ct)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();

        var hosts = await db.MonitoredHosts.Where(h => h.Enabled).ToListAsync(ct);
        if (hosts.Count == 0) return;

        // Run pings concurrently but keep db access single-threaded
        var results = await Task.WhenAll(hosts.Select(h => PingHostAsync(h, ct)));
        foreach (var measurement in results)
            db.LatencyMeasurements.Add(measurement);

        await db.SaveChangesAsync(ct);
    }

    private async Task<LatencyMeasurement> PingHostAsync(MonitoredHost host, CancellationToken ct)
    {
        var timestamp = DateTime.UtcNow;
        try
        {
            using var ping = new System.Net.NetworkInformation.Ping();
            // Resolve hostname if needed
            string target = host.Host;
            if (!System.Net.IPAddress.TryParse(host.Host, out _))
            {
                try
                {
                    var addresses = await System.Net.Dns.GetHostAddressesAsync(host.Host, ct);
                    if (addresses.Length > 0)
                        target = addresses[0].ToString();
                    else
                        return new LatencyMeasurement { MonitoredHostId = host.Id, IsTimeout = true, Timestamp = timestamp };
                }
                catch
                {
                    return new LatencyMeasurement { MonitoredHostId = host.Id, IsTimeout = true, Timestamp = timestamp };
                }
            }

            var reply = await ping.SendPingAsync(target, 3000);
            if (reply.Status == System.Net.NetworkInformation.IPStatus.Success)
            {
                return new LatencyMeasurement
                {
                    MonitoredHostId = host.Id,
                    LatencyMs = reply.RoundtripTime,
                    IsTimeout = false,
                    Timestamp = timestamp
                };
            }
            return new LatencyMeasurement { MonitoredHostId = host.Id, IsTimeout = true, Timestamp = timestamp };
        }
        catch (Exception ex)
        {
            logger.LogDebug(ex, "Ping to {Host} failed", host.Host);
            return new LatencyMeasurement { MonitoredHostId = host.Id, IsTimeout = true, Timestamp = timestamp };
        }
    }

    // ========== UniFi Client Detail → Unified Client ==========

    private static void ApplyUnifiDetail(Client client, UnifiApiService.ClientDetailApiModel detail, bool isWired)
    {
        client.Rssi = detail.Rssi;
        client.Signal = detail.Signal;
        client.UptimeSeconds = detail.Uptime;

        if (isWired)
        {
            client.WifiTechnology = null;
            client.WifiChannel = null;
            client.LinkSpeedMbps = detail.WiredRateMbps;
        }
        else
        {
            client.WifiTechnology = detail.WifiTechnology;
            client.WifiChannel = detail.Channel;
        }

        // Bandwidth calculation from UniFi cumulative byte counters
        if (detail.TxBytes.HasValue && detail.RxBytes.HasValue)
        {
            var prevTx = client.PrevTxBytes;
            var prevRx = client.PrevRxBytes;
            client.TxBytes = detail.TxBytes.Value;
            client.RxBytes = detail.RxBytes.Value;
            // Only calculate rate if we have a previous value
            if (prevTx > 0 || prevRx > 0)
            {
                // Use 5-second interval estimate
                client.TxRate = detail.TxBytes.Value > prevTx ? (detail.TxBytes.Value - prevTx) / 5 : 0;
                client.RxRate = detail.RxBytes.Value > prevRx ? (detail.RxBytes.Value - prevRx) / 5 : 0;
            }
            else if (detail.TxRate.HasValue && detail.RxRate.HasValue)
            {
                // Use the API-provided rates if available
                client.TxRate = detail.TxRate.Value;
                client.RxRate = detail.RxRate.Value;
            }
            client.PrevTxBytes = detail.TxBytes.Value;
            client.PrevRxBytes = detail.RxBytes.Value;
        }
    }

    // ========== Helpers ==========

    private static (string? Ip, int? Port) ParseAddress(string addrRaw)
    {
        // IPv6 with embedded port: "[2001:db8::1]:443"
        if (addrRaw.StartsWith('['))
        {
            var closeBracket = addrRaw.IndexOf(']');
            if (closeBracket > 0)
            {
                var ipv6 = addrRaw[1..closeBracket];
                var rest = addrRaw[(closeBracket + 1)..];
                if (rest.StartsWith(':') && int.TryParse(rest[1..], out var p6))
                    return (ipv6, p6);
                return (ipv6, null);
            }
        }
        // Plain IPv6 (multiple colons) — port always in a separate field
        if (addrRaw.Count(c => c == ':') > 1)
            return (addrRaw, null);
        // IPv4: "1.2.3.4:443" or just "1.2.3.4"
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

    // ========== LLDP/CDP Topology Discovery ==========

    private async Task PollTopologyAsync(RouterOsClient client, AppDbContext db, Device device, CancellationToken ct)
    {
        try
        {
            var neighbors = await client.ExecuteAsync("/ip/neighbor/print", ct);
            if (neighbors.Count == 0) return;

            // Remove stale links for this device
            await db.TopologyLinks.Where(t => t.DeviceId == device.Id).ExecuteDeleteAsync(ct);

            // Build a lookup of known devices by IP and MAC for link matching
            var devicesByIp = await db.Devices.Where(d => d.Id != device.Id)
                .ToDictionaryAsync(d => d.Host, d => d.Id, ct);
            var devicesByMac = await db.Devices.Where(d => d.MacAddress != null && d.Id != device.Id)
                .ToDictionaryAsync(d => d.MacAddress!.ToUpperInvariant(), d => d.Id, ct);

            foreach (var neighbor in neighbors)
            {
                neighbor.TryGetValue("interface", out var localIface);
                neighbor.TryGetValue("identity", out var remoteIdentity);
                neighbor.TryGetValue("address", out var remoteIp);
                neighbor.TryGetValue("interface-name", out var remoteIface);
                neighbor.TryGetValue("platform", out var platform);
                neighbor.TryGetValue("mac-address", out var remoteMac);

                // Try to match to a known device
                Guid? remoteDeviceId = null;
                if (remoteIp != null && devicesByIp.TryGetValue(remoteIp, out var byIp))
                    remoteDeviceId = byIp;
                else if (remoteMac != null && devicesByMac.TryGetValue(remoteMac.ToUpperInvariant(), out var byMac))
                    remoteDeviceId = byMac;

                db.TopologyLinks.Add(new TopologyLink
                {
                    DeviceId = device.Id,
                    LocalInterface = localIface ?? "unknown",
                    RemoteIdentity = remoteIdentity,
                    RemoteIp = remoteIp,
                    RemoteInterface = remoteIface,
                    RemotePlatform = platform,
                    RemoteDeviceId = remoteDeviceId,
                    LastSeenAt = DateTime.UtcNow
                });
            }
        }
        catch (Exception ex)
        {
            logger.LogDebug(ex, "Device {Name}: LLDP/CDP neighbor discovery failed", device.Name);
        }
    }
}
