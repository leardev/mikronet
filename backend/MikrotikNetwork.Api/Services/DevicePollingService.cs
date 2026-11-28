using System.Collections.Concurrent;
using System.Net.Sockets;
using System.Text.RegularExpressions;
using Microsoft.AspNetCore.SignalR;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services.Ids;
using MikrotikNetwork.Api.Services.Polling;

namespace MikrotikNetwork.Api.Services;

public partial class DevicePollingService(
    IServiceScopeFactory scopeFactory,
    IEnumerable<IDevicePoller> pollers,
    GeoIpService geoIp,
    UnifiApiService unifiApi,
    MacVendorService macVendor,
    CredentialProtectionService credentials,
    AlertService alertService,
    IdsService ids,
    ModuleSettings moduleSettings,
    IHttpClientFactory httpClientFactory,
    IHubContext<NetworkHub> hub,
    ClientDirectory clientDirectory,
    ILogger<DevicePollingService> logger) : BackgroundService
{
    private static readonly TimeSpan PollInterval = TimeSpan.FromSeconds(5);

    // Matches "AS12345/NAME" or "AS12345 / NAME" — captures number and name separately
    [GeneratedRegex(@"^AS?(\d+)\s*/\s*(.+)$", RegexOptions.IgnoreCase)]
    private static partial Regex AsnResponseRegex();

    // Maximum time a single device poll task may run before being cancelled.
    // Prevents permanently hung tasks (dead TCP connections) from blocking the entire loop.
    private static readonly TimeSpan DevicePollTimeout = TimeSpan.FromMinutes(2);

    // Track in-flight poll tasks per device — skip cycle if previous is still running
    private readonly ConcurrentDictionary<Guid, Task> _deviceTasks = new();

    // Track when we last polled each device so we can compute accurate elapsed time for rates
    private readonly ConcurrentDictionary<Guid, DateTime> _deviceLastPollTime = new();

    // Track the last time a poll was actually initiated per device (for per-device interval gating)
    private readonly ConcurrentDictionary<Guid, DateTime> _deviceLastPollStart = new();

    // Track previous connection byte totals per device to compute deltas.
    // Keyed by device ID → (connection key → cumulative bytes). Per-device structure
    // avoids O(all-devices) scan during stale key cleanup.
    private readonly ConcurrentDictionary<Guid, ConcurrentDictionary<string, long>> _prevConnectionBytes = new();

    // IP → hostname. Forward DNS (what clients actually resolved, read from the router's DNS cache)
    // is authoritative; PTR results only fill the gaps and are flagged as such because hoster-owned
    // PTR records ('...deploy.static.akamaitechnologies.com') often name the CDN, not the service.
    private readonly ConcurrentDictionary<string, DnsName> _dnsReverseMap = new(StringComparer.OrdinalIgnoreCase);

    private readonly record struct DnsName(string Name, bool FromPtr);

    // IP → when its last PTR lookup failed, so failures aren't retried on every single poll.
    // A timed-out lookup is removed again so a slow resolver doesn't permanently hide a name.
    private readonly ConcurrentDictionary<string, DateTime> _ptrAttempted = new(StringComparer.OrdinalIgnoreCase);
    private static readonly TimeSpan PtrRetryAfter = TimeSpan.FromMinutes(30);

    // Reverse lookups run bounded-concurrent through NativeResolverGate (see that class for why);
    // the batch timeout bounds total time for the whole queue rather than one lookup.
    private const int MaxPtrLookupsPerPoll = 250;
    private static readonly TimeSpan PtrLookupTimeout = TimeSpan.FromSeconds(10);

    // Track the last time each client IP was ARP/ICMP-pinged for liveness verification.
    // Pings are expensive (RouterOS /ping with interval=1 costs ~1s per client). Rate-limiting
    // to once per 60 s per IP reduces RouterOS API load from N pings/5s to N pings/60s.
    private readonly ConcurrentDictionary<string, DateTime> _lastPingTime = new(StringComparer.OrdinalIgnoreCase);

    // Consecutive unanswered liveness pings per client IP. Dozing phones and IoT radios miss a
    // single ARP probe regularly, so one miss only schedules a quick retry; it takes
    // PingMissesForOffline misses in a row to mark a client offline.
    private readonly ConcurrentDictionary<string, int> _pingMisses = new(StringComparer.OrdinalIgnoreCase);
    private const int PingMissesForOffline = 3;
    private static readonly TimeSpan PingRetryAfterMiss = TimeSpan.FromSeconds(10);

    // Live active geo traffic snapshot — rebuilt every poll cycle from current connections
    private volatile IReadOnlyList<ActiveGeoCountryDto> _activeGeoCountries = [];
    public IReadOnlyList<ActiveGeoCountryDto> ActiveGeoCountries => _activeGeoCountries;

    // Live connection snapshot per device — rebuilt every poll cycle from the router connection table
    private readonly ConcurrentDictionary<Guid, (DateTime CapturedAt, IReadOnlyList<ActiveConnectionDto> Items)> _activeConnections = new();

    // A snapshot older than this is dropped so an unreachable router stops showing phantom connections
    private static readonly TimeSpan ConnectionSnapshotMaxAge = TimeSpan.FromSeconds(30);

    public IReadOnlyList<ActiveConnectionDto> ActiveConnections
    {
        get
        {
            var cutoff = DateTime.UtcNow - ConnectionSnapshotMaxAge;
            return _activeConnections.Values
                .Where(s => s.CapturedAt >= cutoff)
                .SelectMany(s => s.Items)
                .OrderByDescending(c => c.TotalBytes)
                .ToList();
        }
    }

    // Last time each aggregated connection transferred data (device → connection key → timestamp).
    // Drives the idle age shown in the live connections view.
    private readonly ConcurrentDictionary<Guid, ConcurrentDictionary<string, DateTime>> _connLastActive = new();

    // Connections the router no longer tracks, kept around briefly so a flow ending is visible
    // in the live view instead of the row silently disappearing (device → connection id → entry).
    private readonly ConcurrentDictionary<Guid, ConcurrentDictionary<string, (DateTime ClosedAt, ActiveConnectionDto Dto)>> _closedConnections = new();

    // Upper bound on how long a closed connection is retained; callers can request less
    private static readonly TimeSpan ClosedConnectionRetention = TimeSpan.FromMinutes(5);

    // Cap on the number of connections published per device — keeps the payload bounded on busy routers
    private const int MaxLiveConnections = 2000;

    // Flows an IDS rule flagged are published even beyond the cap: scans are zero-byte flows and
    // would otherwise be the first thing a bytes-sorted cap drops.
    private const int MaxFlaggedBeyondCap = 500;

    // Address lists change slowly and can be large, so they are read far less often than conntrack
    private static readonly TimeSpan AddressListPollInterval = TimeSpan.FromSeconds(60);
    private readonly ConcurrentDictionary<Guid, DateTime> _lastAddressListPoll = new();
    private readonly DnsCacheSchedule _dnsCacheSchedule = new();

    // Set of MAC addresses reported as connected by the UniFi API (shared between polls)
    private volatile HashSet<string> _unifiConnectedMacs = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>Find the poller that can handle this device, or null.</summary>
    private IDevicePoller? FindPoller(Device device) => pollers.FirstOrDefault(p => p.CanPoll(device));

    public override async Task StopAsync(CancellationToken cancellationToken)
    {
        await base.StopAsync(cancellationToken);
        foreach (var poller in pollers)
            poller.Dispose();
    }

    protected override async Task ExecuteAsync(CancellationToken stoppingToken)
    {
        await Task.Delay(TimeSpan.FromSeconds(5), stoppingToken);

        // Load MAC vendor database in the background
        _ = macVendor.TryLoadFullDatabaseAsync();

        await CloseSessionsLeftOpenAsync(stoppingToken);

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

    /// <summary>Ends sessions that were open when the service last stopped, at the time their client was last seen.</summary>
    private async Task CloseSessionsLeftOpenAsync(CancellationToken ct)
    {
        try
        {
            using var scope = scopeFactory.CreateScope();
            var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
            var open = await db.ClientSessions
                .Where(s => s.DisconnectedAt == null)
                .Select(s => new { Session = s, s.Client.LastSeenAt })
                .ToListAsync(ct);
            // Anything newer than a couple of polls is a quick restart: the session simply continues
            var closed = ClientSessionTracker.CloseStale(open.Select(o => (o.Session, o.LastSeenAt)), DateTime.UtcNow, TimeSpan.FromMinutes(2));
            if (closed == 0) return;
            await db.SaveChangesAsync(ct);
            logger.LogInformation("Closed {Count} client sessions left open while the service was down", closed);
        }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            logger.LogWarning(ex, "Could not close client sessions left open by the previous run");
        }
    }

    private async Task PollAllDevicesAsync(CancellationToken ct)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
        var devices = await db.Devices.ToListAsync(ct);
        await moduleSettings.GetAsync(ct);

        PruneRemovedDeviceState(devices.Select(d => d.Id).ToHashSet());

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
                    // Log a warning if the task has been running for an excessive amount of time
                    if (_deviceLastPollStart.TryGetValue(device.Id, out var startedAt)
                        && (DateTime.UtcNow - startedAt).TotalMinutes > 1)
                    {
                        logger.LogWarning("Device {Name}: poll task stuck for {Elapsed:F0}s — will be cancelled at {Timeout}s",
                            device.Name, (DateTime.UtcNow - startedAt).TotalSeconds, DevicePollTimeout.TotalSeconds);
                    }
                    continue;
                }

                // Per-device polling interval — skip if not enough time has elapsed
                var interval = device.PollingIntervalSeconds > 0 ? device.PollingIntervalSeconds : 5;
                if (_deviceLastPollStart.TryGetValue(device.Id, out var lastStart)
                    && (DateTime.UtcNow - lastStart).TotalSeconds < interval)
                {
                    continue;
                }
                _deviceLastPollStart[device.Id] = DateTime.UtcNow;

                var task = PollDeviceWithTimeoutAsync(device.Id, device.Name, ct);
                _deviceTasks[device.Id] = task;
                tasks.Add(task);
            }
        }

        // Poll latency targets
        tasks.Add(PollLatencyAsync(ct));

        await Task.WhenAll(tasks);
    }

    /// <summary>
    /// Drops in-memory per-device state for devices that were deleted, so their connection
    /// snapshots and byte baselines don't linger for the lifetime of the process.
    /// </summary>
    private void PruneRemovedDeviceState(HashSet<Guid> knownDeviceIds)
    {
        foreach (var id in _activeConnections.Keys)
            if (!knownDeviceIds.Contains(id)) _activeConnections.TryRemove(id, out _);
        foreach (var id in _closedConnections.Keys)
            if (!knownDeviceIds.Contains(id)) _closedConnections.TryRemove(id, out _);
        foreach (var id in _connLastActive.Keys)
            if (!knownDeviceIds.Contains(id)) _connLastActive.TryRemove(id, out _);
        foreach (var id in _prevConnectionBytes.Keys)
            if (!knownDeviceIds.Contains(id)) _prevConnectionBytes.TryRemove(id, out _);
        foreach (var id in _deviceTasks.Keys)
            if (!knownDeviceIds.Contains(id)) _deviceTasks.TryRemove(id, out _);
        foreach (var id in _deviceLastPollTime.Keys)
            if (!knownDeviceIds.Contains(id)) _deviceLastPollTime.TryRemove(id, out _);
        foreach (var id in _deviceLastPollStart.Keys)
            if (!knownDeviceIds.Contains(id)) _deviceLastPollStart.TryRemove(id, out _);
        _dnsCacheSchedule.RetainDevices(knownDeviceIds);
        foreach (var id in _lastAddressListPoll.Keys)
            if (!knownDeviceIds.Contains(id))
            {
                _lastAddressListPoll.TryRemove(id, out _);
                ids.ForgetDevice(id);
            }
    }

    /// <summary>
    /// Diffs the new set of open connections against the previously published snapshot and
    /// records the ones the router dropped, then returns every closed connection still inside
    /// the retention window so the view can show a flow ending rather than a row vanishing.
    /// </summary>
    private List<ActiveConnectionDto> TrackClosedConnections(
        Guid deviceId, IReadOnlyList<ActiveConnectionDto> openConnections, DateTime now)
    {
        var store = _closedConnections.GetOrAdd(deviceId, _ => new ConcurrentDictionary<string, (DateTime, ActiveConnectionDto)>());
        var openIds = openConnections.Select(c => c.Id).ToHashSet();

        if (_activeConnections.TryGetValue(deviceId, out var previous))
            foreach (var conn in previous.Items)
                if (conn.IsOpen && !openIds.Contains(conn.Id))
                    store.TryAdd(conn.Id, (now, conn));

        foreach (var (id, entry) in store)
            if (openIds.Contains(id) || now - entry.ClosedAt > ClosedConnectionRetention)
                store.TryRemove(id, out _);

        return [.. store.Values
            .Select(e => e.Dto with
            {
                IsOpen = false,
                IsActive = false,
                TxRate = 0,
                RxRate = 0,
                ClosedSeconds = (now - e.ClosedAt).TotalSeconds,
                TimeoutSeconds = null,
            })
            .OrderByDescending(c => c.TotalBytes)];
    }

    /// <summary>
    /// Wraps device polling with a hard timeout to prevent permanently hung tasks
    /// from blocking the entire polling loop (e.g., dead TCP connections to RouterOS).
    /// </summary>
    private async Task PollDeviceWithTimeoutAsync(Guid deviceId, string deviceName, CancellationToken ct)
    {
        using var cts = CancellationTokenSource.CreateLinkedTokenSource(ct);
        cts.CancelAfter(DevicePollTimeout);
        try
        {
            await PollDeviceWithOwnScopeAsync(deviceId, cts.Token);
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested)
        {
            // The per-device timeout fired (not the global stopping token).
            // Dispose the connection to force reconnection next cycle.
            var poller = pollers.FirstOrDefault(p => p is Polling.RouterOsPoller) as Polling.RouterOsPoller;
            poller?.DisposeConnection(deviceId);
            logger.LogWarning("Device {Name}: poll timed out after {Timeout}s — connection disposed",
                deviceName, DevicePollTimeout.TotalSeconds);
        }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            logger.LogWarning(ex, "Device {Name}: poll task failed unexpectedly", deviceName);
        }
    }

    private async Task PollDeviceWithOwnScopeAsync(Guid deviceId, CancellationToken ct)
    {
        using var scope = scopeFactory.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
        var device = await db.Devices.FindAsync([deviceId], ct);
        if (device == null) return;

        var transitions = await PollDeviceAsync(db, device, ct);
        await db.SaveChangesAsync(ct);

        // Only after saving, so the pages these events refresh already read the new state
        if (transitions.Count > 0) clientDirectory.Invalidate();
        foreach (var t in transitions)
        {
            if (t.Change == ClientSessionTracker.Change.Disconnected)
                await hub.ClientDisconnected(t.Client.MacAddress, t.Client.Hostname);
            else
                await hub.ClientConnected(t.Client.MacAddress, t.Client.Hostname, t.Client.IpAddress);
        }
    }

    /// <returns>The clients that connected, disconnected or changed machine during this poll.</returns>
    private async Task<IReadOnlyList<ClientSessionTracker.Transition>> PollDeviceAsync(AppDbContext db, Device device, CancellationToken ct)
    {
        var poller = FindPoller(device);
        if (poller == null)
        {
            logger.LogWarning("No poller registered for device {Name} (type {Type})", device.Name, device.DeviceType);
            device.Status = DeviceStatus.Error;
            return [];
        }

        var prevStatus = device.Status;
        try
        {
            var now = DateTime.UtcNow;
            var elapsedSeconds = _deviceLastPollTime.TryGetValue(device.Id, out var lastPoll)
                ? Math.Max(1.0, (now - lastPoll).TotalSeconds)
                : PollInterval.TotalSeconds;
            _deviceLastPollTime[device.Id] = now;

            var password = credentials.Unprotect(device.EncryptedPassword);
            var modules = moduleSettings.Current;

            // Prepare cross-device data for switch ARP enrichment
            IReadOnlyDictionary<string, KnownMacInfo>? knownMacIps = null;
            if (device.DeviceType == DeviceType.RouterOsSwitch
                || device.DeviceType == DeviceType.SwitchOsSwitch)
            {
                var crossDeviceIps = await db.ArpEntries
                    .Where(a => a.DeviceId != device.Id && a.IpAddress != "")
                    .Select(a => new { MacUp = a.MacAddress.ToUpper(), a.IpAddress, a.Ipv6Address, a.Hostname })
                    .ToListAsync(ct);
                var dict = new Dictionary<string, KnownMacInfo>(StringComparer.OrdinalIgnoreCase);
                foreach (var row in crossDeviceIps)
                    if (!dict.ContainsKey(row.MacUp))
                        dict[row.MacUp] = new KnownMacInfo(row.IpAddress, row.Ipv6Address, row.Hostname);
                knownMacIps = dict;
            }

            // --- Poll device via the interface ---
            var result = await poller.PollAsync(new DevicePollContext(device, password, knownMacIps, CollectTopology: modules.Topology), ct);

            // --- Apply system info to Device entity ---
            if (result.CpuUsage.HasValue) device.CpuUsage = result.CpuUsage.Value;
            if (result.MemoryUsed.HasValue) device.MemoryUsed = result.MemoryUsed;
            if (result.MemoryTotal.HasValue) device.MemoryTotal = result.MemoryTotal;
            if (result.UptimeSeconds.HasValue) device.UptimeSeconds = result.UptimeSeconds;
            if (result.Model != null) device.Model = result.Model;
            if (result.FirmwareVersion != null) device.FirmwareVersion = result.FirmwareVersion;
            if (result.SerialNumber != null) device.SerialNumber = result.SerialNumber;
            if (result.MacAddress != null) device.MacAddress = result.MacAddress;

            // --- Persist WAN info (routers only) ---
            if (result.WanInfo != null)
                await PersistWanInfoAsync(db, device, result.WanInfo, ct);

            // --- Persist ARP entries ---
            var secondaryIpsByMac = await PersistArpEntriesAsync(db, device, result.ArpEntries, ct);

            // Switches' ARP rows are partly borrowed from other devices, so only a router's own table is evidence
            if (device.DeviceType == DeviceType.RouterOsRouter && modules.Security)
                ids.ObserveArp(device.Id, result.ArpEntries, now);

            // --- Apply DHCP hostnames to ARP entries, and build IP → MAC lookup ---
            // The lease host-name is re-applied on every poll, never just when missing: one MAC can
            // serve different machines over time (docking stations, USB NICs, swapped SD cards), and
            // the current lease is the only signal that tells us which one is plugged in right now.
            var arpForMapping = await db.ArpEntries.Where(a => a.DeviceId == device.Id).ToListAsync(ct);
            foreach (var arp in arpForMapping)
            {
                var macKey = arp.MacAddress.ToUpperInvariant();
                // A bound lease without a host-name means a different, nameless machine now holds the MAC
                var hostname = result.DhcpHostnames.TryGetValue(macKey, out var leaseName) ? leaseName
                    : result.DhcpBoundMacs.Contains(macKey) ? null
                    : arp.Hostname;
                if (!string.Equals(arp.Hostname, hostname, StringComparison.Ordinal))
                {
                    logger.LogDebug("Device {Name}: hostname for {Mac} changed {Old} → {New}",
                        device.Name, arp.MacAddress, arp.Hostname ?? "(none)", hostname ?? "(none)");
                    arp.Hostname = hostname;
                }
            }

            // Offline rows keep their last addresses for days, so after DHCP hands an address to
            // another MAC (a laptop moving onto a docking station) two rows claim it. The live
            // owner must win: complete entries first, then the most recently seen.
            var ipToMac = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            foreach (var arp in arpForMapping.OrderByDescending(a => a.IsComplete).ThenByDescending(a => a.LastSeenAt))
            {
                if (!string.IsNullOrEmpty(arp.IpAddress))
                    ipToMac.TryAdd(arp.IpAddress, arp.MacAddress.ToUpperInvariant());
                if (arp.Ipv6Address != null)
                    foreach (var ip6 in arp.Ipv6Address.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
                        ipToMac.TryAdd(ip6, arp.MacAddress.ToUpperInvariant());
            }
            // Also add secondary IPs
            foreach (var (mac, ips) in secondaryIpsByMac)
                foreach (var ip in ips)
                    ipToMac.TryAdd(ip, mac.ToUpperInvariant());

            // Add the router's own IPs (all interface addresses) mapped to the device MAC.
            // These IPs aren't in the ARP table since a router doesn't ARP for itself,
            // but traffic originating from the router (DNS upstream, NTP, VPN, OSPF)
            // uses these as SourceIp and needs to be linked to the router client.
            if (!string.IsNullOrEmpty(device.MacAddress))
            {
                var routerMac = device.MacAddress.ToUpperInvariant();
                foreach (var ownIp in result.OwnIpAddresses)
                    ipToMac.TryAdd(ownIp, routerMac);
            }

            // --- Router-specific: DNS cache + connection tracking ---
            var perClientBytes = new Dictionary<string, (long TxBytes, long RxBytes)>(StringComparer.OrdinalIgnoreCase);
            List<(byte[] Network, int Prefix)> localSubnets = [];
            (long TxBytes, long RxBytes) routerOwnBytes = (0, 0);
            RouterOsClient? rosClient = null;

            if (poller is RouterOsPoller ros)
            {
                rosClient = await ros.GetConnectionAsync(device, password, ct);

                // DNS cache enrichment (if enabled) — names flows and, as a fallback, static-IP clients.
                // The connection poll reads the cache when it is due (see DnsCacheSchedule).
                var dnsEnrichment = await db.AppSettings.FindAsync(["traffic.dnsEnrichment"], ct);
                var readDnsCache = (dnsEnrichment == null || dnsEnrichment.Value == "true") && (modules.NeedsFlowDetails || modules.Clients);

                // Connection tracking → Traffic + Geo + per-client bandwidth
                (perClientBytes, localSubnets, routerOwnBytes) = await PollConnectionsWithClientBytesAsync(
                    rosClient, db, device, result.LanInterfaces.ToHashSet(StringComparer.OrdinalIgnoreCase),
                    result.OwnIpAddresses.ToHashSet(StringComparer.OrdinalIgnoreCase), ipToMac, elapsedSeconds, modules, readDnsCache, ct);

                if (device.DeviceType == DeviceType.RouterOsRouter && modules.Security)
                    await PollAddressListsAsync(rosClient, device, ct);
            }

            // --- Sync unified Client records ---
            var transitions = await SyncMikrotikClientsAsync(db, device,
                result.DhcpVendorClasses.ToDictionary(StringComparer.OrdinalIgnoreCase),
                result.DhcpBoundMacs,
                perClientBytes, localSubnets, routerOwnBytes,
                result.OwnIpAddresses.ToHashSet(StringComparer.OrdinalIgnoreCase),
                result.UnresolvedArpIps.ToHashSet(StringComparer.OrdinalIgnoreCase),
                secondaryIpsByMac, elapsedSeconds, rosClient, modules.Clients, ct);

            // --- Persist topology from neighbors ---
            if (modules.Topology)
            {
                await PersistTopologyAsync(db, device, result.Neighbors, ct);
                await PersistLayer2Async(db, device, result.BridgeHosts, result.Vlans, ct);
            }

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
            return transitions;
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested)
        {
            poller.DisposeConnection(device.Id);
            device.Status = DeviceStatus.Offline;
            alertService.Enqueue(AlertEventType.DeviceOffline, $"Device '{device.Name}' timed out", device.Id.ToString());
            // Only on change: an unreachable device fails every poll, and each broadcast is a toast in every open UI
            if (prevStatus != DeviceStatus.Offline)
                await hub.DeviceStatusChanged(device.Id, device.Name, "Offline");
            logger.LogDebug("Device {Name} timed out", device.Name);
        }
        catch (SocketException)
        {
            poller.DisposeConnection(device.Id);
            device.Status = DeviceStatus.Offline;
            alertService.Enqueue(AlertEventType.DeviceOffline, $"Device '{device.Name}' is offline (socket error)", device.Id.ToString());
            if (prevStatus != DeviceStatus.Offline)
                await hub.DeviceStatusChanged(device.Id, device.Name, "Offline");
            logger.LogDebug("Device {Name} is offline (socket error)", device.Name);
        }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            poller.DisposeConnection(device.Id);
            device.Status = DeviceStatus.Error;
            alertService.Enqueue(AlertEventType.DeviceOffline, $"Device '{device.Name}' error: {ex.Message}", device.Id.ToString());
            if (prevStatus != DeviceStatus.Error)
                await hub.DeviceStatusChanged(device.Id, device.Name, "Error");
            logger.LogWarning(ex, "Error polling device {Name}", device.Name);
        }
        return [];
    }

    // ========== Persist WAN info ==========

    // Cache external WAN lookups to avoid hitting ip.leardev.de every poll cycle
    private DateTime _lastWanExternalLookup = DateTime.MinValue;
    private string? _cachedAsn;
    private string? _cachedPublicIpv4;
    private string? _cachedPublicIpv6;
    // If IPv6 is unreachable on this host, remember and skip until next service restart
    private bool _ipv6Unreachable;
    private static readonly TimeSpan WanExternalLookupInterval = TimeSpan.FromMinutes(5);

    private async Task PersistWanInfoAsync(
        AppDbContext db, Device device, PolledWanInfo polled, CancellationToken ct)
    {
        // Fetch ASN and public IP info periodically
        if (DateTime.UtcNow - _lastWanExternalLookup > WanExternalLookupInterval)
        {
            await FetchExternalWanInfoAsync(polled.IpAddress, ct);
            _lastWanExternalLookup = DateTime.UtcNow;
        }

        var existing = await db.WanInfos.FirstOrDefaultAsync(w => w.DeviceId == device.Id, ct);
        if (existing != null)
        {
            existing.IpAddress = polled.IpAddress;
            existing.Ipv6Address = polled.Ipv6Address;
            existing.Gateway = polled.Gateway;
            existing.Ipv6Gateway = polled.Ipv6Gateway;
            existing.Dns1 = polled.Dns1;
            existing.Dns2 = polled.Dns2;
            existing.Dns3 = polled.Dns3;
            existing.Dns4 = polled.Dns4;
            existing.Interface = polled.Interface;
            existing.UptimeSeconds = polled.UptimeSeconds;
            existing.IspName = _cachedAsn;
            existing.PublicIpv4 = _cachedPublicIpv4;
            existing.PublicIpv6 = _cachedPublicIpv6;
            existing.UpdatedAt = DateTime.UtcNow;
        }
        else
        {
            db.WanInfos.Add(new WanInfo
            {
                DeviceId = device.Id,
                IpAddress = polled.IpAddress,
                Ipv6Address = polled.Ipv6Address,
                Gateway = polled.Gateway,
                Ipv6Gateway = polled.Ipv6Gateway,
                Dns1 = polled.Dns1,
                Dns2 = polled.Dns2,
                Dns3 = polled.Dns3,
                Dns4 = polled.Dns4,
                Interface = polled.Interface,
                UptimeSeconds = polled.UptimeSeconds,
                IspName = _cachedAsn,
                PublicIpv4 = _cachedPublicIpv4,
                PublicIpv6 = _cachedPublicIpv6,
            });
        }
    }

    private async Task FetchExternalWanInfoAsync(string? wanIp, CancellationToken ct)
    {
        try
        {
            var client = httpClientFactory.CreateClient("WanLookup");
            client.Timeout = TimeSpan.FromSeconds(10);

            // Fetch ASN info from ip.leardev.de/as (format: "AS12345/NAME")
            try
            {
                var asResponse = await client.GetStringAsync("https://ip.leardev.de/as", ct);
                var match = AsnResponseRegex().Match(asResponse.Trim());
                _cachedAsn = match.Success
                    ? match.Groups[2].Value.Trim()
                    : asResponse.Trim();
            }
            catch (Exception ex)
            {
                logger.LogDebug(ex, "Failed to fetch ASN from ip.leardev.de/as");
            }

            // Fetch public IPv4
            try
            {
                var ipv4 = await client.GetStringAsync("https://ip4.leardev.de/ip", ct);
                _cachedPublicIpv4 = ipv4.Trim();
            }
            catch (Exception ex)
            {
                logger.LogDebug(ex, "Failed to fetch public IPv4 from ip4.leardev.de/ip");
            }

            // Fetch public IPv6
            if (!_ipv6Unreachable)
            {
                try
                {
                    var ipv6 = await client.GetStringAsync("https://ip6.leardev.de/ip", ct);
                    _cachedPublicIpv6 = ipv6.Trim();
                }
                catch (HttpRequestException ex) when (ex.InnerException is System.Net.Sockets.SocketException se
                    && se.SocketErrorCode == System.Net.Sockets.SocketError.NetworkUnreachable)
                {
                    _ipv6Unreachable = true;
                    logger.LogDebug("IPv6 is not available on this host — skipping public IPv6 lookups");
                }
                catch (Exception ex)
                {
                    logger.LogDebug(ex, "Failed to fetch public IPv6 from ip6.leardev.de/ip");
                    // IPv6 may not be available — not an error
                }
            }

            // If WAN IP is NOT in CGNAT range and matches public IPv4, clear the separate public field
            if (wanIp != null && _cachedPublicIpv4 != null &&
                string.Equals(wanIp, _cachedPublicIpv4, StringComparison.OrdinalIgnoreCase) &&
                !IsCgnatIp(wanIp))
            {
                _cachedPublicIpv4 = null; // No need to show separately — WAN IP is already public
            }
        }
        catch (Exception ex)
        {
            logger.LogDebug(ex, "Failed to fetch external WAN info");
        }
    }

    private static bool IsCgnatIp(string ip)
    {
        if (!System.Net.IPAddress.TryParse(ip, out var addr)) return false;
        var bytes = addr.GetAddressBytes();
        // CGNAT range: 100.64.0.0/10 → first byte 100, second byte 64-127
        return bytes.Length == 4 && bytes[0] == 100 && bytes[1] >= 64 && bytes[1] <= 127;
    }

    // ========== Persist ARP entries from poller result ==========

    private async Task<Dictionary<string, HashSet<string>>> PersistArpEntriesAsync(
        AppDbContext db, Device device, IReadOnlyList<PolledArpEntry> polledEntries, CancellationToken ct)
    {
        var secondaryIpsByMac = new Dictionary<string, HashSet<string>>(StringComparer.OrdinalIgnoreCase);
        var now = DateTime.UtcNow;

        var existing = await db.ArpEntries
            .Where(a => a.DeviceId == device.Id)
            .ToDictionaryAsync(a => a.MacAddress.ToUpperInvariant(), ct);

        var seenMacs = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        foreach (var polled in polledEntries)
        {
            var macUpper = polled.MacAddress.ToUpperInvariant();
            seenMacs.Add(macUpper);

            // Track secondary IPv4 addresses
            if (polled.AllIpv4Addresses.Count > 1)
            {
                var secondary = new HashSet<string>(polled.AllIpv4Addresses, StringComparer.OrdinalIgnoreCase);
                if (polled.IpAddress != null) secondary.Remove(polled.IpAddress);
                if (secondary.Count > 0)
                    secondaryIpsByMac[macUpper] = secondary;
            }

            if (existing.TryGetValue(macUpper, out var entry))
            {
                entry.IpAddress = polled.IpAddress ?? string.Empty;
                entry.Ipv6Address = polled.Ipv6Addresses;
                if (polled.LinkLocalIpv6 != null) entry.LinkLocalIpv6 = polled.LinkLocalIpv6;
                if (device.DeviceType == DeviceType.RouterOsRouter || entry.Interface == null)
                    entry.Interface = polled.Interface;
                entry.IsComplete = polled.IsComplete;
                entry.LastSeenAt = now;
                if (polled.Hostname != null)
                    entry.Hostname = polled.Hostname;
            }
            else
            {
                var newEntry = new ArpEntry
                {
                    DeviceId = device.Id,
                    IpAddress = polled.IpAddress ?? string.Empty,
                    Ipv6Address = polled.Ipv6Addresses,
                    LinkLocalIpv6 = polled.LinkLocalIpv6,
                    MacAddress = polled.MacAddress,
                    Interface = polled.Interface,
                    IsComplete = polled.IsComplete,
                    LastSeenAt = now,
                    Hostname = polled.Hostname,
                };
                db.ArpEntries.Add(newEntry);
                existing[macUpper] = newEntry;
            }
        }

        // Mark stale entries as offline
        foreach (var kv in existing)
        {
            if (!seenMacs.Contains(kv.Key))
                kv.Value.IsComplete = false;
        }

        return secondaryIpsByMac;
    }

    // ========== Persist topology from poller result ==========

    private async Task PersistTopologyAsync(AppDbContext db, Device device, IReadOnlyList<PolledNeighbor> neighbors, CancellationToken ct)
    {
        if (neighbors.Count == 0) return;

        await db.TopologyLinks.Where(t => t.DeviceId == device.Id).ExecuteDeleteAsync(ct);

        var devicesByIp = await db.Devices.Where(d => d.Id != device.Id)
            .ToDictionaryAsync(d => d.Host, d => d.Id, ct);
        var devicesByMac = await db.Devices.Where(d => d.MacAddress != null && d.Id != device.Id)
            .ToDictionaryAsync(d => d.MacAddress!.ToUpperInvariant(), d => d.Id, ct);

        foreach (var neighbor in neighbors)
        {
            Guid? remoteDeviceId = null;
            if (neighbor.RemoteIp != null && devicesByIp.TryGetValue(neighbor.RemoteIp, out var byIp))
                remoteDeviceId = byIp;
            else if (neighbor.RemoteMac != null && devicesByMac.TryGetValue(neighbor.RemoteMac.ToUpperInvariant(), out var byMac))
                remoteDeviceId = byMac;

            db.TopologyLinks.Add(new TopologyLink
            {
                DeviceId = device.Id,
                LocalInterface = neighbor.LocalInterface,
                RemoteIdentity = neighbor.RemoteIdentity,
                RemoteIp = neighbor.RemoteIp,
                RemoteInterface = neighbor.RemoteInterface,
                RemotePlatform = neighbor.RemotePlatform,
                RemoteDeviceId = remoteDeviceId,
                LastSeenAt = DateTime.UtcNow
            });
        }
    }

    private static async Task PersistLayer2Async(AppDbContext db, Device device,
        IReadOnlyList<PolledBridgeHost> bridgeHosts, IReadOnlyList<PolledVlan> vlans, CancellationToken ct)
    {
        await db.BridgeHostEntries.Where(b => b.DeviceId == device.Id).ExecuteDeleteAsync(ct);
        await db.DeviceVlans.Where(v => v.DeviceId == device.Id).ExecuteDeleteAsync(ct);

        var now = DateTime.UtcNow;
        db.BridgeHostEntries.AddRange(bridgeHosts.Select(h => new BridgeHostEntry
        {
            DeviceId = device.Id,
            MacAddress = h.MacAddress,
            Interface = h.Interface,
            VlanId = h.VlanId,
            LastSeenAt = now,
        }));
        db.DeviceVlans.AddRange(vlans.Select(v => new DeviceVlan
        {
            DeviceId = device.Id,
            VlanId = v.VlanId,
            Name = v.Name,
            TaggedPorts = string.Join(',', v.TaggedPorts),
            UntaggedPorts = string.Join(',', v.UntaggedPorts),
        }));
    }

    // ========== DNS Cache → IP→Domain Reverse Map ==========

    /// <summary>
    /// Parses a RouterOS duration such as "13h41m34s", "1d2h" or "9m59s" into seconds.
    /// Returns null for the empty/absent values RouterOS uses on non-expiring entries.
    /// </summary>
    public static double? ParseRouterOsDuration(string? value)
    {
        if (string.IsNullOrWhiteSpace(value)) return null;

        double total = 0;
        double current = 0;
        var sawDigit = false;
        var sawUnit = false;

        foreach (var c in value)
        {
            if (char.IsAsciiDigit(c))
            {
                current = current * 10 + (c - '0');
                sawDigit = true;
                continue;
            }

            if (!sawDigit) return null;

            var multiplier = c switch
            {
                'w' => 604800d,
                'd' => 86400d,
                'h' => 3600d,
                'm' => 60d,
                's' => 1d,
                _ => -1d,
            };
            if (multiplier < 0) return null;

            total += current * multiplier;
            current = 0;
            sawDigit = false;
            sawUnit = true;
        }

        // A bare number (no unit at all) is reported in seconds by some RouterOS builds
        if (sawDigit) total += current;
        else if (!sawUnit) return null;

        return total;
    }

    private async Task PollDnsCacheAsync(RouterOsClient client, CancellationToken ct)
    {
        var countBefore = _dnsReverseMap.Count;
        try
        {
            var entries = await client.ExecuteWordsAsync("/ip/dns/cache/print", DnsProplist, ct);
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
                _dnsReverseMap[resolvedIp] = new DnsName(name.ToLowerInvariant(), FromPtr: false);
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
            var staticEntries = await client.ExecuteWordsAsync("/ip/dns/static/print", DnsProplist, ct);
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
                _dnsReverseMap[resolvedIp] = new DnsName(name.ToLowerInvariant(), FromPtr: false);
            }
        }
        catch (Exception ex)
        {
            logger.LogDebug(ex, "Failed to poll static DNS entries (non-critical)");
        }
    }

    // ========== Address lists (IDS) ==========

    // Conntrack rows carry ~30 fields (packet counters, rates, flags); only these are read. Asking for
    // fewer cuts the router's serialization work and the payload of the largest table we poll.
    private static readonly string[] ConnectionProplist =
    [
        "=.proplist=protocol,src-address,dst-address,src-port,dst-port,reply-src-address,orig-bytes,repl-bytes,orig-fasttrack-bytes,repl-fasttrack-bytes,tcp-state,timeout",
    ];

    private static readonly string[] DnsProplist = ["=.proplist=name,type,data,address"];

    /// <summary>
    /// Reads dynamic address-list entries (added by the router's own firewall rules) for the IDS.
    /// Only dynamic entries are requested: static lists can hold whole imported blocklists.
    /// </summary>
    private async Task PollAddressListsAsync(RouterOsClient client, Device device, CancellationToken ct)
    {
        var now = DateTime.UtcNow;
        if (_lastAddressListPoll.TryGetValue(device.Id, out var last) && now - last < AddressListPollInterval) return;
        _lastAddressListPoll[device.Id] = now;

        string[] words = ["?dynamic=true", "=.proplist=list,address,dynamic,timeout,comment"];
        var rows = new List<Dictionary<string, string>>();
        try
        {
            rows.AddRange(await client.ExecuteWordsAsync("/ip/firewall/address-list/print", words, ct));
            try { rows.AddRange(await client.ExecuteWordsAsync("/ipv6/firewall/address-list/print", words, ct)); }
            catch (Exception ex) when (ex is not OperationCanceledException) { /* IPv6 disabled */ }
        }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            logger.LogDebug(ex, "Device {Name}: address-list poll failed", device.Name);
            return;
        }
        ids.ObserveAddressLists(device.Id, rows, now);

        // Router settings for the hardening checks change rarely, so they share this cadence
        var tables = new Dictionary<string, IReadOnlyList<Dictionary<string, string>>>();
        foreach (var path in RouterHardeningRules.Paths)
        {
            try { tables[path] = await client.ExecuteAsync(path, ct); }
            catch (Exception ex) when (ex is not OperationCanceledException) { /* package missing or no permission */ }
        }
        ids.ObserveRouterConfig(device.Id, device.Name, tables, now);
    }

    // ========== Connection Tracking → Traffic + Geo + Per-Client Bytes ==========

    private async Task<(Dictionary<string, (long TxBytes, long RxBytes)>, List<(byte[] Network, int Prefix)>, (long TxBytes, long RxBytes))> PollConnectionsWithClientBytesAsync(
        RouterOsClient client, AppDbContext db, Device device, HashSet<string> lanInterfaces, HashSet<string> routerOwnIps, Dictionary<string, string> ipToMac, double elapsedSeconds, ModuleState modules, bool readDnsCache, CancellationToken ct)
    {
        var perClientBytes = new Dictionary<string, (long TxBytes, long RxBytes)>(StringComparer.OrdinalIgnoreCase);
        List<(byte[] Network, int Prefix)> localSubnets = [];
        long routerTxBytes = 0, routerRxBytes = 0;

        if (!modules.Connections)
        {
            _activeConnections.TryRemove(device.Id, out _);
            _closedConnections.TryRemove(device.Id, out _);
            _connLastActive.TryRemove(device.Id, out _);
        }
        if (!modules.Map) _activeGeoCountries = [];

        // Switches don't perform IP routing — their firewall connection table is empty or
        // reflects only management traffic. Skip connection tracking entirely for switches
        // so they don't pollute geo/app traffic data or the live map view.
        // Likewise when no enabled module uses the table: it is the largest thing we read from the router.
        if (device.DeviceType == DeviceType.RouterOsSwitch || !modules.NeedsConnectionTable)
        {
            _activeConnections.TryRemove(device.Id, out _);
            _closedConnections.TryRemove(device.Id, out _);
            _connLastActive.TryRemove(device.Id, out _);
            // Stale byte baselines would turn into one huge delta once the table is read again
            _prevConnectionBytes.TryRemove(device.Id, out _);
            // No flows to name: the cache only feeds static-IP client names, so the periodic refresh is enough
            if (readDnsCache && _dnsCacheSchedule.ShouldDump(device.Id, DateTime.UtcNow, [], _ => true))
                await PollDnsCacheAsync(client, ct);
            localSubnets = await FetchLocalSubnetsAsync(client, lanInterfaces, ct);
            return (perClientBytes, localSubnets, (routerTxBytes, routerRxBytes));
        }

        var flowDetails = modules.NeedsFlowDetails;
        var writeTraffic = modules.WritesTrafficEntries;

        try
        {
            var connections = await client.ExecuteWordsAsync("/ip/firewall/connection/print", ConnectionProplist, ct);

            // Also collect IPv6 connections; graceful no-op if IPv6 is disabled
            List<Dictionary<string, string>> connections6 = [];
            try { connections6 = await client.ExecuteWordsAsync("/ipv6/firewall/connection/print", ConnectionProplist, ct); }
            catch { /* IPv6 not enabled */ }

            // Merge both tables — processing is identical; addresses are just wider
            var allConnections = connections.Concat(connections6).ToList();

            // Read after the connection table, so a destination looked up just now is already in it
            if (readDnsCache && _dnsCacheSchedule.ShouldDump(device.Id, DateTime.UtcNow,
                    ConnectionDestinationIps(allConnections), ip => _dnsReverseMap.ContainsKey(ip)))
                await PollDnsCacheAsync(client, ct);

            // Fetch subnets only from LAN interfaces so we can identify local clients
            // without picking up ISP/carrier/VPN-side addresses.
            localSubnets = await FetchLocalSubnetsAsync(client, lanInterfaces, ct);
            logger.LogDebug("Device {Name}: fetched {Count} local subnets (LAN only)", device.Name, localSubnets.Count);

            var now = DateTime.UtcNow;
            var bucketTime = new DateTime(now.Year, now.Month, now.Day, now.Hour, 0, 0, DateTimeKind.Utc);

            // Build a snapshot of current cumulative bytes keyed by connection identifier
            // and compute per-app / per-geo / per-client aggregates from DELTAS only
            var trafficAgg = new Dictionary<(string App, string? SourceIp, string? DstDomain), (string Protocol, int Port, int SrcPort, string? DstIp, string? DstDomain, string? DstAsn, long TxBytes, long RxBytes, bool IsRouterOwn)>();
            var geoAgg = new Dictionary<string, (string? CountryName, long TxBytes, long RxBytes, long Count)>();

            // Debug: log first connection's raw fields to diagnose classification
            if (allConnections.Count > 0 && logger.IsEnabled(LogLevel.Debug))
            {
                var sample = allConnections[0];
                var keys = string.Join(", ", sample.Select(kv => $"{kv.Key}={kv.Value}"));
                logger.LogDebug("Connection sample: {Keys}", keys);
            }

            // Live connection snapshot, aggregated per client/peer/port/protocol.
            // Also the source for the map's live geo view (rolled up by country below).
            var liveConns = new Dictionary<(string ClientIp, string PeerIp, int Port, string Proto),
                (string? Mac, string? Domain, string App, string? AsName, string? AsDomain, string? CountryCode,
                 string? CountryName, long Tx, long Rx, long DeltaTx, long DeltaRx, int Count, string? TcpState,
                 bool IsRouterOwn, int? SrcPort, bool HasNewConn, double? Timeout, bool IsInbound)>();

            int skippedNoProto = 0, skippedSrcNotLocal = 0;
            // Keys of rows whose byte baseline is tracked; anything else in _prevConnectionBytes has closed
            var activeKeys = new HashSet<string>(allConnections.Count, StringComparer.Ordinal);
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
                conn.TryGetValue("tcp-state", out var tcpState);
                conn.TryGetValue("timeout", out var timeoutRaw);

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
                if (NetworkHelpers.IsLinkLocalIp(srcIp)) continue;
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
                var connKey = $"{srcAddrRaw}:{srcPortStr}:{dstAddrRaw}:{dstPortStr}:{proto}";
                activeKeys.Add(connKey);
                var deviceConnBytes = _prevConnectionBytes.GetOrAdd(device.Id, _ => new ConcurrentDictionary<string, long>());
                var isNewConn = !deviceConnBytes.TryGetValue(connKey, out var prevTotal);
                var currentTotal = totalTx + totalRx;
                deviceConnBytes[connKey] = currentTotal;

                // Delta = new bytes since last poll for this connection. A connection seen for the
                // first time has no baseline, so its cumulative bytes are not counted as a delta.
                var deltaTx = isNewConn ? 0 : (totalTx + totalRx > prevTotal ? totalTx + totalRx - prevTotal : 0);
                // Split delta proportionally between TX and RX
                long deltaForTx = 0, deltaForRx = 0;
                if (deltaTx > 0 && (totalTx + totalRx) > 0)
                {
                    var ratio = (double)totalTx / (totalTx + totalRx);
                    deltaForTx = (long)(deltaTx * ratio);
                    deltaForRx = deltaTx - deltaForTx;
                }

                // Determine effective client and peer IPs:
                // - Normal outbound: client = src (local), peer = dst (external)
                // - DSTNAT inbound: client = reply-src (local server), peer = src (external)
                var clientIp = isDstNat ? dstNatLocalIp! : srcIp;
                var peerIp = isDstNat ? srcIp : dstIp;
                var isRouterOwn = routerOwnIps.Contains(clientIp);

                GeoIpResult? geo = null;
                string? dstDomain = null;
                string app = "";
                int? srcPort = null;
                if (flowDetails)
                {
                    geo = geoIp.Lookup(peerIp);

                    // Resolve peer domain from DNS cache (PTR lookups are batched after the loop)
                    _dnsReverseMap.TryGetValue(peerIp, out var dns);
                    dstDomain = dns.Name;

                    // Client's local (ephemeral) port. Most services are identified by destination
                    // port, but a few pin a fixed source port instead (e.g. some UDP game protocols).
                    srcPort = int.TryParse(srcPortStr, out var spNum) ? spNum : null;

                    // Classify application — done for every active connection (not just those with
                    // new bytes) so the live connection view can label idle connections too.
                    // Entries whose PTR lookup only completes later are re-classified in the second pass below.
                    app = ApplicationClassifier.Classify(proto, dstPort, geo?.AsName, geo?.AsDomain, dstDomain, dns.FromPtr, srcPort);

                    var asName = geo?.AsName;

                    // Live connection snapshot — includes idle connections so the view mirrors
                    // the router's actual connection table.
                    var connAggKey = (clientIp, peerIp, dstPort ?? 0, proto.ToUpperInvariant());
                    ipToMac.TryGetValue(clientIp, out var clientMac);
                    var timeout = ParseRouterOsDuration(timeoutRaw);
                    if (liveConns.TryGetValue(connAggKey, out var lc))
                    {
                        liveConns[connAggKey] = (lc.Mac ?? clientMac, lc.Domain ?? dstDomain, lc.App, lc.AsName ?? asName,
                            lc.AsDomain ?? geo?.AsDomain, lc.CountryCode, lc.CountryName,
                            lc.Tx + totalTx, lc.Rx + totalRx, lc.DeltaTx + deltaForTx, lc.DeltaRx + deltaForRx,
                            lc.Count + 1, lc.TcpState ?? tcpState, lc.IsRouterOwn,
                            // Ephemeral source ports differ per connection — only keep a shared one
                            lc.SrcPort == srcPort ? lc.SrcPort : null, lc.HasNewConn || isNewConn,
                            // Freshest member wins: the aggregate lives as long as its longest-lived connection
                            lc.Timeout is null || timeout > lc.Timeout ? timeout : lc.Timeout, lc.IsInbound);
                    }
                    else
                    {
                        liveConns[connAggKey] = (clientMac, dstDomain, app, asName, geo?.AsDomain,
                            geo?.CountryCode == "??" ? null : geo?.CountryCode, geo?.CountryName,
                            totalTx, totalRx, deltaForTx, deltaForRx, 1, tcpState, isRouterOwn, srcPort, isNewConn, timeout, isDstNat);
                    }
                }
                var dstAsn = geo?.AsName;

                // Skip if no new bytes (connection was already tracked)
                if (deltaForTx == 0 && deltaForRx == 0) continue;

                // Router's own IPs: track bytes for the device client entry.
                // Traffic entries are still stored (so client detail shows app breakdown)
                // but flagged as router-originated so theyre excluded from the global
                // application summary and geo/map views to avoid double-counting VPN/NAT.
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

                // Aggregate DELTA traffic by app + client IP + destination domain
                if (writeTraffic)
                {
                    var aggKey = (app, clientIp, dstDomain);
                    if (!trafficAgg.TryGetValue(aggKey, out var existingTraffic))
                    {
                        trafficAgg[aggKey] = (proto.ToUpperInvariant(), dstPort ?? 0, srcPort ?? 0, peerIp, dstDomain, dstAsn, deltaForTx, deltaForRx, isRouterOwn);
                    }
                    else
                    {
                        trafficAgg[aggKey] = (existingTraffic.Protocol, existingTraffic.Port, existingTraffic.SrcPort, existingTraffic.DstIp,
                            existingTraffic.DstDomain, existingTraffic.DstAsn ?? dstAsn,
                            existingTraffic.TxBytes + deltaForTx, existingTraffic.RxBytes + deltaForRx, existingTraffic.IsRouterOwn || isRouterOwn);
                    }
                }

                // Aggregate DELTA geo traffic — skip router-originated to avoid
                // double-counting VPN tunnels (client traffic already counted under the client)
                if (modules.Map && !isRouterOwn && geo != null && geo.CountryCode != "??")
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
            if (_prevConnectionBytes.TryGetValue(device.Id, out var devConnBytes))
            {
                foreach (var key in devConnBytes.Keys)
                {
                    if (!activeKeys.Contains(key))
                        devConnBytes.TryRemove(key, out _);
                }
            }

            // --- Batched PTR resolution ---
            // Every peer IP in the connection table that still has no name is resolved, not only the
            // ones that transferred bytes this cycle — otherwise idle connections stay nameless.
            // Busiest peers go first so the per-poll cap only ever drops the least interesting ones.
            var ptrRetryCutoff = DateTime.UtcNow - PtrRetryAfter;
            var unmappedIps = liveConns
                .Where(kv => !_dnsReverseMap.ContainsKey(kv.Key.PeerIp)
                    && (!_ptrAttempted.TryGetValue(kv.Key.PeerIp, out var failedAt) || failedAt < ptrRetryCutoff))
                .GroupBy(kv => kv.Key.PeerIp, StringComparer.OrdinalIgnoreCase)
                .Select(g => (Ip: g.Key, Bytes: g.Sum(kv => kv.Value.Tx + kv.Value.Rx)))
                .OrderByDescending(x => x.Bytes)
                .Take(MaxPtrLookupsPerPoll)
                .Select(x => x.Ip)
                .ToList();

            if (unmappedIps.Count > 0)
            {
                using var ptrCts = new CancellationTokenSource(PtrLookupTimeout);
                var ptrTasks = unmappedIps.Select(async ip =>
                {
                    _ptrAttempted[ip] = DateTime.UtcNow;
                    try
                    {
                        // See NativeResolverGate — PTR lookups use their own gate so this bulk
                        // background sweep can never starve interactive favicon fetches.
                        await NativeResolverGate.PtrLookup.WaitAsync(ptrCts.Token);
                        try
                        {
                            var hostEntry = await System.Net.Dns.GetHostEntryAsync(ip, ptrCts.Token);
                            if (hostEntry.HostName != ip)
                            {
                                // TryAdd: a forward-DNS name resolved in the meantime must not be replaced
                                _dnsReverseMap.TryAdd(ip, new DnsName(hostEntry.HostName.ToLowerInvariant(), FromPtr: true));
                                _ptrAttempted.TryRemove(ip, out _);
                            }
                        }
                        finally
                        {
                            NativeResolverGate.PtrLookup.Release();
                        }
                    }
                    catch (OperationCanceledException)
                    {
                        // Hit the batch deadline rather than a real NXDOMAIN — try again next poll
                        _ptrAttempted.TryRemove(ip, out _);
                    }
                    catch { /* no PTR record / resolver error — back off until the retry window passes */ }
                });
                await Task.WhenAll(ptrTasks);
                logger.LogDebug("Batched PTR resolution: attempted {Count} IPs", unmappedIps.Count);
            }

            // Apply the names that just arrived (and any the DNS cache picked up in the meantime)
            // to the snapshot before it is published, so a connection is labelled on the same poll
            // that resolved it instead of only on the next one.
            foreach (var key in liveConns.Keys.ToList())
            {
                var lc = liveConns[key];
                if (!_dnsReverseMap.TryGetValue(key.PeerIp, out var dns) || dns.Name == lc.Domain) continue;
                var geo = geoIp.Lookup(key.PeerIp);
                lc.Domain = dns.Name;
                lc.App = ApplicationClassifier.Classify(key.Proto, key.Port == 0 ? null : key.Port,
                    geo?.AsName, geo?.AsDomain, dns.Name, dns.FromPtr, lc.SrcPort);
                liveConns[key] = lc;
            }

            // Publish live geo snapshot — rolled up from the same connection snapshot the live
            // connections view uses. Router-originated traffic is excluded to avoid
            // double-counting VPN/NAT tunnels.
            if (modules.Map)
                _activeGeoCountries = liveConns.Values
                .Where(c => !c.IsRouterOwn && c.CountryCode != null)
                .GroupBy(c => c.CountryCode!)
                .Select(g => new ActiveGeoCountryDto(
                    g.Key,
                    g.Select(c => c.CountryName).FirstOrDefault(n => n != null),
                    g.Sum(c => (long)c.Count),
                    g.Sum(c => c.Tx),
                    g.Sum(c => c.Rx)))
                .OrderByDescending(c => c.TxBytes + c.RxBytes)
                .ToList();

            // Publish live connection snapshot — capped so busy routers can't blow up the payload.
            if (modules.Connections || modules.Security)
            {
                var snapshotTime = DateTime.UtcNow;
                var lastActive = _connLastActive.GetOrAdd(device.Id, _ => new ConcurrentDictionary<string, DateTime>());
                var allOpenConnections = liveConns
                    .Select(kv =>
                    {
                        var key = $"{kv.Key.ClientIp}|{kv.Key.PeerIp}|{kv.Key.Port}|{kv.Key.Proto}";
                        // Byte deltas are only available from a connection's second poll onwards, so a
                        // freshly established connection counts as active even though its delta is 0.
                        var isActive = kv.Value.DeltaTx + kv.Value.DeltaRx > 0 || kv.Value.HasNewConn;
                        if (isActive || !lastActive.ContainsKey(key)) lastActive[key] = snapshotTime;
                        double? idleSeconds = lastActive.TryGetValue(key, out var seen)
                            ? (snapshotTime - seen).TotalSeconds
                            : null;

                        return new ActiveConnectionDto(
                            Id: $"{device.Id}|{key}",
                            DeviceId: device.Id,
                            DeviceName: device.Name,
                            Protocol: kv.Key.Proto,
                            ClientIp: kv.Key.ClientIp,
                            ClientMac: kv.Value.Mac,
                            ClientName: null,
                            ClientIcon: null,
                            ClientId: null,
                            PeerIp: kv.Key.PeerIp,
                            Port: kv.Key.Port == 0 ? null : kv.Key.Port,
                            SourcePort: kv.Value.SrcPort,
                            Domain: kv.Value.Domain,
                            Application: kv.Value.App,
                            AsName: kv.Value.AsName,
                            AsDomain: kv.Value.AsDomain,
                            CountryCode: kv.Value.CountryCode,
                            CountryName: kv.Value.CountryName,
                            TxBytes: kv.Value.Tx,
                            RxBytes: kv.Value.Rx,
                            TotalBytes: kv.Value.Tx + kv.Value.Rx,
                            TxRate: (long)(kv.Value.DeltaTx / elapsedSeconds),
                            RxRate: (long)(kv.Value.DeltaRx / elapsedSeconds),
                            ConnectionCount: kv.Value.Count,
                            TcpState: kv.Value.TcpState,
                            IsRouterOriginated: kv.Value.IsRouterOwn,
                            IsActive: isActive,
                            IdleSeconds: idleSeconds,
                            IsOpen: true,
                            ClosedSeconds: null,
                            TimeoutSeconds: kv.Value.Timeout,
                            IsInbound: kv.Value.IsInbound);
                    })
                    .OrderByDescending(c => c.TotalBytes)
                    .ToList();

                // IDS rules see the whole table; only the published snapshot is capped
                IReadOnlySet<string> flagged = modules.Security
                    ? ids.EvaluateConnections(device.Id, allOpenConnections, snapshotTime)
                    : new HashSet<string>();

                if (modules.Connections)
                {
                    var openConnections = allOpenConnections.Count <= MaxLiveConnections
                        ? allOpenConnections
                        : [.. allOpenConnections.Take(MaxLiveConnections),
                           .. allOpenConnections.Skip(MaxLiveConnections).Where(c => flagged.Contains(c.Id)).Take(MaxFlaggedBeyondCap)];

                    // Must run before the snapshot is replaced — it diffs against the previous one.
                    var closedConnections = TrackClosedConnections(device.Id, openConnections, snapshotTime);
                    _activeConnections[device.Id] = (snapshotTime, [.. openConnections, .. closedConnections]);
                }

                // Forget activity timestamps for connections the router no longer reports
                var liveKeys = liveConns.Keys
                    .Select(k => $"{k.ClientIp}|{k.PeerIp}|{k.Port}|{k.Proto}")
                    .ToHashSet();
                foreach (var key in lastActive.Keys)
                    if (!liveKeys.Contains(key))
                        lastActive.TryRemove(key, out _);
            }

            // --- Second-pass reclassification ---
            // _dnsReverseMap is more complete than when the connection loop ran (PTR lookups from
            // this cycle and DNS cache entries updated by other connections).
            // Classification is a pure function of protocol/port/ASN/hostname, so simply run it
            // again with the latest hostname — this also fixes shared CDN IPs whose DNS entry was
            // overwritten by another connection in the meantime.
            var reclassified = new Dictionary<(string App, string? SrcIp, string? Domain),
                (string Protocol, int Port, int SrcPort, string? DstIp, string? DstDomain, string? DstAsn, long TxBytes, long RxBytes, bool IsRouterOwn)>();
            var keysToRemove = new List<(string App, string? SrcIp, string? Domain)>();

            foreach (var (key, data) in trafficAgg)
            {
                var (app, srcIp, domain) = key;

                string? newDomain = null;
                var fromPtr = false;
                if (data.DstIp != null && _dnsReverseMap.TryGetValue(data.DstIp, out var latest))
                {
                    newDomain = latest.Name;
                    fromPtr = latest.FromPtr;
                }
                newDomain ??= domain;

                if (newDomain == null) continue; // no domain at all → nothing new to classify with

                var geo = data.DstIp != null ? geoIp.Lookup(data.DstIp) : null;
                var freshApp = ApplicationClassifier.Classify(data.Protocol, data.Port, geo?.AsName, geo?.AsDomain, newDomain, fromPtr, data.SrcPort);

                if (freshApp == app && newDomain == domain) continue; // no change

                keysToRemove.Add(key);
                var newKey = (freshApp, srcIp, newDomain);
                var newData = (data.Protocol, data.Port, data.SrcPort, data.DstIp, newDomain, data.DstAsn, data.TxBytes, data.RxBytes, data.IsRouterOwn);
                if (reclassified.TryGetValue(newKey, out var existing))
                    reclassified[newKey] = (existing.Protocol, existing.Port, existing.SrcPort, existing.DstIp, existing.DstDomain,
                        existing.DstAsn ?? newData.DstAsn, existing.TxBytes + newData.TxBytes,
                        existing.RxBytes + newData.RxBytes, existing.IsRouterOwn || newData.IsRouterOwn);
                else
                    reclassified[newKey] = newData;
            }

            foreach (var key in keysToRemove) trafficAgg.Remove(key);
            foreach (var (key, data) in reclassified) trafficAgg[key] = data;

            if (keysToRemove.Count > 0)
                logger.LogDebug("Second-pass reclassification: {Count} entries refined", keysToRemove.Count);

            // Save delta traffic entries in a single batch (only non-zero)
            var geoCache = new Dictionary<string, string?>();
            var trafficBatch = new List<TrafficEntry>(trafficAgg.Count);
            foreach (var ((app, sourceIp, _), data) in trafficAgg)
            {
                if (data.TxBytes == 0 && data.RxBytes == 0) continue;
                // Cache geo lookups to avoid redundant MMDB reads for the same IP
                string? countryCode;
                var geoKey = data.DstIp ?? "";
                if (!geoCache.TryGetValue(geoKey, out countryCode))
                {
                    countryCode = geoIp.Lookup(geoKey)?.CountryCode;
                    geoCache[geoKey] = countryCode;
                }
                trafficBatch.Add(new TrafficEntry
                {
                    DeviceId = device.Id,
                    Timestamp = now,
                    Application = app.Length > 100 ? app[..100] : app,
                    Protocol = data.Protocol.Length > 10 ? data.Protocol[..10] : data.Protocol,
                    Port = data.Port,
                    TxBytes = data.TxBytes,
                    RxBytes = data.RxBytes,
                    SourceIp = sourceIp,
                    SourceMac = sourceIp != null ? ipToMac.GetValueOrDefault(sourceIp) : null,
                    DestinationIp = data.DstIp,
                    DestinationDomain = data.DstDomain?.Length > 255 ? data.DstDomain[..255] : data.DstDomain,
                    DestinationAsn = data.DstAsn?.Length > 200 ? data.DstAsn[..200] : data.DstAsn,
                    DestinationCountry = countryCode,
                    IsRouterOriginated = data.IsRouterOwn
                });
            }
            db.TrafficEntries.AddRange(trafficBatch);

            // Upsert DELTA geo traffic summaries (hourly buckets) — pre-load all existing
            // buckets for this hour in one query instead of N individual lookups.
            var geoCountryCodes = geoAgg.Keys.ToList();
            var existingGeoBuckets = geoCountryCodes.Count == 0 ? new Dictionary<string, GeoTrafficSummary>() : await db.GeoTrafficSummaries
                .Where(g => g.BucketTime == bucketTime && geoCountryCodes.Contains(g.CountryCode))
                .ToDictionaryAsync(g => g.CountryCode, ct);

            foreach (var (countryCode2, data) in geoAgg)
            {
                if (data.TxBytes == 0 && data.RxBytes == 0) continue;

                if (existingGeoBuckets.TryGetValue(countryCode2, out var existingGeo))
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
                        CountryCode = countryCode2,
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

    /// <summary>
    /// The name a client goes by. The DHCP host-name (already on the ARP row, re-applied from the
    /// live lease each poll) is what the machine calls itself and follows a MAC to whichever machine
    /// holds it right now, so it always wins. Static-IP hosts send none; for them the router's DNS
    /// names the address — IPv4 first, then each IPv6 address (SLAAC hosts are often only in DNS by
    /// their AAAA record).
    /// </summary>
    private string? ClientHostname(string? leaseHostname, string? ipv4, IEnumerable<string> ipv6s)
    {
        if (leaseHostname != null) return leaseHostname;
        if (ipv4 != null && _dnsReverseMap.TryGetValue(ipv4, out var v4)) return v4.Name;
        foreach (var ip6 in ipv6s)
            if (_dnsReverseMap.TryGetValue(ip6.Trim(), out var v6)) return v6.Name;
        return null;
    }

    private async Task<List<ClientSessionTracker.Transition>> SyncMikrotikClientsAsync(
        AppDbContext db, Device device,
        Dictionary<string, string> dhcpVendorClasses,
        IReadOnlySet<string> dhcpBoundMacs,
        Dictionary<string, (long TxBytes, long RxBytes)> perClientBytes,
        List<(byte[] Network, int Prefix)> localSubnets,
        (long TxBytes, long RxBytes) routerOwnBytes,
        HashSet<string> routerOwnIps,
        HashSet<string> unresolvedArpIps,
        Dictionary<string, HashSet<string>> secondaryIpsByMac,
        double elapsedSeconds,
        RouterOsClient? rosClient,
        bool clientsModule,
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

            // Drop ghost clients the connection-tracking fallback invented for IPs the router
            // probed and nobody answered. Traffic to these IPs is unanswered scan/discovery noise.
            foreach (var ip in unresolvedArpIps)
            {
                var ghostMac = SyntheticMacFromIp(ip).ToUpperInvariant();
                if (!existingClients.TryGetValue(ghostMac, out var ghost)) continue;
                db.Clients.Remove(ghost);
                existingClients.Remove(ghostMac);
                logger.LogDebug("Removed ghost client {Mac} for unresolved IP {Ip}", ghostMac, ip);
            }

            // Synthetic clients only exist while connection tracking keeps seeing their flows.
            // Once a flow stops for good, retire the record instead of listing it forever.
            var syntheticExpiry = now - SyntheticClientLifetime;
            foreach (var mac in existingClients.Keys.ToList())
            {
                var candidate = existingClients[mac];
                if (!mac.StartsWith(SyntheticMacPrefix, StringComparison.OrdinalIgnoreCase)) continue;
                if (candidate.IpAddress == null || !IsInLocalSubnet(candidate.IpAddress, localSubnets)) continue;
                if (candidate.LastSeenAt >= syntheticExpiry) continue;
                db.Clients.Remove(candidate);
                existingClients.Remove(mac);
                logger.LogDebug("Removed expired synthetic client {Mac} ({Ip})", mac, candidate.IpAddress);
            }

            // Earlier versions also invented clients for IPv6 addresses, from the first five bytes
            // of the address — the network prefix — so every unmatched IPv6 address of every host
            // collapsed into one record whose name and address flipped each poll. Drop those.
            foreach (var mac in existingClients.Keys.ToList())
            {
                var candidate = existingClients[mac];
                if (candidate.IpAddress == null || !candidate.IpAddress.Contains(':')) continue;
                if (!string.Equals(SyntheticMacFromIp(candidate.IpAddress), mac, StringComparison.OrdinalIgnoreCase)) continue;
                db.Clients.Remove(candidate);
                existingClients.Remove(mac);
                logger.LogInformation("Removed legacy IPv6 placeholder client {Mac} ({Ip})", mac, candidate.IpAddress);
            }

            // Track which IPs were serviced via ARP so we can handle the rest from connection data.
            // Pre-register IPs from ALL ARP entries (including incomplete/stale ones) to prevent
            // connection-tracking from creating synthetic duplicates for IPs that already have
            // a real client record. Incomplete entries won't mark the client as connected, but
            // they DO claim the IP to avoid duplicates.
            var arpKnownIps = new HashSet<string>(unresolvedArpIps, StringComparer.OrdinalIgnoreCase);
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
                // A bound lease without a host-name is a nameless machine on this MAC: the stored name
                // belongs to whoever held it before and must not be reused.
                var leaseOwnsMac = dhcpBoundMacs.Contains(macUpper);
                var arpIp6s = arp.Ipv6Address?.Split(',', StringSplitOptions.RemoveEmptyEntries) ?? [];
                var hostname = ClientHostname(arp.Hostname, arp.IpAddress, arpIp6s);

                if (arp.IpAddress != null) arpKnownIps.Add(arp.IpAddress);
                foreach (var ip6 in arpIp6s) arpKnownIps.Add(ip6);

                dhcpVendorClasses.TryGetValue(macUpper, out var vendorClass);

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
                    if (arp.LinkLocalIpv6 != null) client.LinkLocalIpv6 = arp.LinkLocalIpv6;
                    if (hostname != null) client.Hostname = hostname;
                    // Only clear a name this poller owns; UniFi-sourced names follow the MAC on their own
                    else if (leaseOwnsMac && client.Source == "Mikrotik") client.Hostname = null;
                    if (vendorClass != null) client.DhcpVendorClass = vendorClass;
                    // Prefer interface info from routers over switches
                    if (device.DeviceType == DeviceType.RouterOsRouter || client.Interface == null)
                        client.Interface = arp.Interface;

                    // Client is in ARP table — but only mark connected if there's actual traffic
                    // OR the client was already connected. Stale ARP entries (IsComplete=true but
                    // device gone) must not re-promote a ping-verified-offline client. Actual
                    // reconnection is confirmed by non-zero traffic or a successful ARP-ping.
                    if (clientBytes.TxBytes > 0 || clientBytes.RxBytes > 0 || client.IsConnected)
                    {
                        client.IsConnected = true;
                        client.LastSeenAt = now;
                    }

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
                        LinkLocalIpv6 = arp.LinkLocalIpv6,
                        Hostname = hostname,
                        DhcpVendorClass = vendorClass,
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
                if (!IsSyntheticClientIp(ip)) continue;
                if (arpKnownIps.Contains(ip)) continue; // already handled above
                if (!IsInLocalSubnet(ip, localSubnets)) continue; // skip IPs outside router's interface subnets
                if (NetworkHelpers.IsLinkLocalIp(ip)) continue; // skip link-local addresses (fe80::, 169.254.x.x)

                // Generate a stable synthetic MAC from the IP so we can track this client across polls
                var synMac = SyntheticMacFromIp(ip);
                var macUpper = synMac.ToUpperInvariant();
                _dnsReverseMap.TryGetValue(ip, out var dnsEntry);
                var hostname = dnsEntry.Name;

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

                var routerMac = RouterClientMac(device);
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
                var routerMacFallback = RouterClientMac(device);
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
                if (IsSyntheticClientIp(ip) && !arpKnownIps.Contains(ip) && IsInLocalSubnet(ip, localSubnets))
                    handledMacs.Add(SyntheticMacFromIp(ip).ToUpperInvariant());
            // Add the router's own MAC
            var routerMacForDisconnect = RouterClientMac(device);
            handledMacs.Add(routerMacForDisconnect);

            // Build set of MACs this device has ever reported in ARP (current + historical)
            var deviceKnownMacs = new HashSet<string>(
                await db.ArpEntries
                    .Where(a => a.DeviceId == device.Id)
                    .Select(a => a.MacAddress.ToUpperInvariant())
                    .Distinct()
                    .ToListAsync(ct),
                StringComparer.OrdinalIgnoreCase);
            // Also include the router's own MAC and synthetic MACs. Synthetic clients from earlier
            // polls must stay eligible too, otherwise a client whose flows expired never goes offline.
            deviceKnownMacs.Add(routerMacForDisconnect);
            foreach (var (ip, _) in perClientBytes)
                if (IsSyntheticClientIp(ip) && !arpKnownIps.Contains(ip) && IsInLocalSubnet(ip, localSubnets))
                    deviceKnownMacs.Add(SyntheticMacFromIp(ip).ToUpperInvariant());
            foreach (var (mac, existingClient) in existingClients)
                if (mac.StartsWith(SyntheticMacPrefix, StringComparison.OrdinalIgnoreCase)
                    && existingClient.IpAddress != null
                    && IsInLocalSubnet(existingClient.IpAddress, localSubnets))
                    deviceKnownMacs.Add(mac);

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

            // --- ARP-ping verify zero-traffic ARP clients via RouterOS ---
            // RouterOS keeps stale ARP entries (complete=true) for offline devices long after
            // they disconnect. To avoid false "online" status, we ARP-ping zero-traffic clients
            // from the router. ARP operates at Layer 2 — devices MUST respond to ARP requests
            // to function on the network, so it cannot be firewalled (unlike ICMP).
            // ARP entries store the physical bridge port (e.g. sfp-sw01), but ARP-ping requires
            // the bridge interface itself. We fetch bridge port memberships to resolve this.
            // Only the Clients module shows this precision, and it costs the router ~1s per idle client.
            if (rosClient != null && device.DeviceType == DeviceType.RouterOsRouter && clientsModule)
            {
                // Build set of IPs that appeared in connection tracking this cycle — these clients
                // are actively communicating even if their computed rate is 0 (first cycle, timing).
                var activeIps = new HashSet<string>(perClientBytes.Keys, StringComparer.OrdinalIgnoreCase);

                // Fetch bridge port→bridge mapping so we can resolve ARP interfaces
                var portToBridge = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
                try
                {
                    var bridgePorts = await rosClient.ExecuteCachedAsync("/interface/bridge/port/print", RouterOsReadAge.Config, ct);
                    foreach (var bp in bridgePorts)
                    {
                        if (bp.TryGetValue("interface", out var port) && bp.TryGetValue("bridge", out var bridge))
                            portToBridge[port] = bridge;
                    }
                }
                catch { /* non-fatal — fall back to ICMP ping if bridge info unavailable */ }

                // Build MAC → ARP interface lookup
                var macToArpIface = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
                foreach (var arp in arpEntries)
                {
                    if (arp.Interface != null)
                        macToArpIface[arp.MacAddress.ToUpperInvariant()] = arp.Interface;
                }

                var pingCandidates = new List<(string Mac, Client Client, string? ArpInterface)>();
                var pingCooldown = TimeSpan.FromSeconds(60);
                var now2 = DateTime.UtcNow;
                foreach (var (mac, existingClient) in existingClients)
                {
                    if (!existingClient.IsConnected) continue;
                    if (!arpMacs.Contains(mac)) continue;
                    if (existingClient.IpAddress == null) continue;
                    // Skip clients seen in connection tracking — they're actively communicating
                    if (existingClient.TxRate > 0 || existingClient.RxRate > 0 || activeIps.Contains(existingClient.IpAddress))
                    {
                        _pingMisses.TryRemove(existingClient.IpAddress, out _);
                        continue;
                    }
                    // Skip the router itself
                    if (mac.Equals(routerMacForDisconnect, StringComparison.OrdinalIgnoreCase)) continue;
                    // Rate-limit: only ping each IP at most once per 60 seconds.
                    // RouterOS /ping with interval=1 costs ~1 s per client; without throttling,
                    // N idle clients add N extra seconds to every 5-second poll cycle.
                    if (_lastPingTime.TryGetValue(existingClient.IpAddress, out var lastPing)
                        && (now2 - lastPing) < pingCooldown)
                        continue;
                    macToArpIface.TryGetValue(mac, out var arpIface);
                    pingCandidates.Add((mac, existingClient, arpIface));
                }

                if (pingCandidates.Count > 0)
                    logger.LogDebug("Ping-verifying {Count} zero-traffic ARP clients", pingCandidates.Count);

                foreach (var (mac, candidate, arpIface) in pingCandidates)
                {
                    // Record the ping attempt time before executing so the cooldown applies
                    // even if the ping throws (prevents hammering a misbehaving device).
                    _lastPingTime[candidate.IpAddress!] = DateTime.UtcNow;
                    try
                    {
                        List<Dictionary<string, string>> pingResult;

                        // Resolve bridge port → bridge interface for ARP-ping
                        var bridgeIface = arpIface != null && portToBridge.TryGetValue(arpIface, out var br) ? br : arpIface;

                        if (bridgeIface != null)
                        {
                            // ARP-ping on the resolved bridge interface (Layer 2, unfirewallable)
                            pingResult = await rosClient.ExecuteAsync("/ping", [
                                ("address", candidate.IpAddress!),
                                ("arp-ping", "yes"),
                                ("interface", bridgeIface),
                                ("count", "1"),
                                ("interval", "1")
                            ], ct);
                        }
                        else
                        {
                            // No interface info — fall back to ICMP
                            pingResult = await rosClient.ExecuteAsync("/ping", [
                                ("address", candidate.IpAddress!),
                                ("count", "1"),
                                ("interval", "1")
                            ], ct);
                        }

                        var reachable = pingResult.Any(r =>
                            r.TryGetValue("time", out _) ||
                            (r.TryGetValue("received", out var recv) && recv != "0"));

                        if (reachable)
                        {
                            _pingMisses.TryRemove(candidate.IpAddress!, out _);
                            continue;
                        }
                        var misses = _pingMisses.AddOrUpdate(candidate.IpAddress!, 1, (_, n) => n + 1);
                        if (misses < PingMissesForOffline)
                        {
                            // Probe again soon instead of after the full cooldown
                            _lastPingTime[candidate.IpAddress!] = DateTime.UtcNow - pingCooldown + PingRetryAfterMiss;
                            continue;
                        }
                        _pingMisses.TryRemove(candidate.IpAddress!, out _);
                        candidate.IsConnected = false;
                        logger.LogDebug("Ping verify: {Ip} ({Host}) unreachable {Misses}× — marking offline",
                            candidate.IpAddress, candidate.Hostname ?? mac, misses);
                    }
                    catch (Exception ex)
                    {
                        logger.LogDebug(ex, "Ping verify failed for {Ip}", candidate.IpAddress);
                    }
                }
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
                var real = clients.FirstOrDefault(c => !c.MacAddress.StartsWith(SyntheticMacPrefix, StringComparison.OrdinalIgnoreCase))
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
            if (!clientsModule) return [];

            // A client may have several open sessions (e.g. after a crash): the newest one counts
            var openSessions = (await db.ClientSessions
                .Where(s => s.DisconnectedAt == null)
                .ToListAsync(ct))
                .GroupBy(s => s.ClientId)
                .ToDictionary(g => g.Key, g => g.OrderByDescending(s => s.ConnectedAt).First());
            // Sessions that ended within the reconnect grace may simply continue
            var graceStart = now - ClientSessionTracker.ReconnectGrace;
            var recentlyClosed = (await db.ClientSessions
                .Where(s => s.DisconnectedAt != null && s.DisconnectedAt >= graceStart)
                .ToListAsync(ct))
                .Where(s => !openSessions.ContainsKey(s.ClientId))
                .GroupBy(s => s.ClientId)
                .ToDictionary(g => g.Key, g => g.OrderByDescending(s => s.DisconnectedAt).First());

            var transitions = ClientSessionTracker.Apply(existingClients.Values, openSessions, recentlyClosed,
                client => SessionTraffic(client, perClientBytes, routerOwnBytes, routerMacForDisconnect),
                session => db.ClientSessions.Add(session), now);
            foreach (var t in transitions.Where(t => t.Change == ClientSessionTracker.Change.IdentityChanged))
                logger.LogInformation("Client {Mac}: now {New} (was {Old}) — new session", t.Client.MacAddress, t.Client.Hostname, t.PreviousHostname);
            return transitions;
        }
        catch (Exception ex)
        {
            logger.LogWarning(ex, "Failed to sync unified clients from {Name}", device.Name);
            return [];
        }
    }

    /// <summary>The router's own client record: its MAC, or a placeholder derived from the device id when it reports none.</summary>
    private static string RouterClientMac(Device device)
    {
        var id = device.Id.ToString();
        return (device.MacAddress ?? $"02:FF:{id[..2]}:{id[2..4]}:{id[4..6]}:{id[6..8]}").ToUpperInvariant();
    }

    /// <summary>A client's bytes this poll: its IPv4 and every IPv6 address, plus the router's own traffic for the router.</summary>
    private static (long TxBytes, long RxBytes) SessionTraffic(Client client,
        Dictionary<string, (long TxBytes, long RxBytes)> perClientBytes, (long TxBytes, long RxBytes) routerOwnBytes, string routerMac)
    {
        long tx = 0, rx = 0;
        if (perClientBytes.TryGetValue(client.IpAddress ?? "", out var v4)) { tx += v4.TxBytes; rx += v4.RxBytes; }
        if (!string.IsNullOrEmpty(client.Ipv6Address))
            foreach (var ip6 in client.Ipv6Address.Split(',', StringSplitOptions.RemoveEmptyEntries))
                if (perClientBytes.TryGetValue(ip6, out var v6)) { tx += v6.TxBytes; rx += v6.RxBytes; }
        if (string.Equals(client.MacAddress, routerMac, StringComparison.OrdinalIgnoreCase))
        {
            tx += routerOwnBytes.TxBytes;
            rx += routerOwnBytes.RxBytes;
        }
        return (tx, rx);
    }

    // ========== Network Helpers ==========

    /// <summary>Fetches IP/mask pairs only from LAN interfaces to define "local" subnets.</summary>
    private static async Task<List<(byte[] Network, int Prefix)>> FetchLocalSubnetsAsync(RouterOsClient client, HashSet<string> lanInterfaces, CancellationToken ct)
    {
        var result = new List<(byte[], int)>();
        // IPv4 addresses
        try
        {
            var addresses = await client.ExecuteCachedAsync("/ip/address/print", RouterOsReadAge.Dynamic, ct);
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
            var addresses6 = await client.ExecuteCachedAsync("/ipv6/address/print", RouterOsReadAge.Dynamic, ct);
            foreach (var addr in addresses6)
            {
                if (lanInterfaces.Count > 0 && addr.TryGetValue("interface", out var iface) && !lanInterfaces.Contains(iface)) continue;
                ParseAndAddSubnet(addr, result);
            }
        }
        catch { /* IPv6 not enabled */ }

        return result;
    }

    private static void ParseAndAddSubnet(Dictionary<string, string> addr, List<(byte[], int)> result)
    {
        if (!addr.TryGetValue("address", out var cidr)) return;
        var slash = cidr.IndexOf('/');
        if (slash < 0) return;
        var ipPart = cidr[..slash];
        if (!int.TryParse(cidr[(slash + 1)..], out var prefix)) return;
        if (!System.Net.IPAddress.TryParse(ipPart, out var parsed)) return;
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

    /// <summary>Prefix of MAC addresses synthesized from an IPv4 address by <see cref="SyntheticMacFromIp"/>.</summary>
    private const string SyntheticMacPrefix = "02:00:";

    /// <summary>How long a synthetic client survives without being seen in connection tracking.</summary>
    private static readonly TimeSpan SyntheticClientLifetime = TimeSpan.FromHours(24);

    /// <summary>
    /// Only IPv4 addresses get a placeholder client. An IPv6 address the neighbour table has not
    /// tied to a MAC yet (a fresh privacy address) belongs to a device that already has a record
    /// under its MAC; inventing a second one per rotating address would split one device in many.
    /// </summary>
    private static bool IsSyntheticClientIp(string ip) => !ip.Contains(':');

    /// <summary>IPv4 → "02:00:a:b:c:d". For IPv6 this yields the legacy placeholder format, only used to find and remove those.</summary>
    private static string SyntheticMacFromIp(string ip)
    {
        if (!System.Net.IPAddress.TryParse(ip, out var addr)) return "02:00:00:00:00:00";
        var b = addr.GetAddressBytes();
        if (b.Length == 4)
            return $"{SyntheticMacPrefix}{b[0]:X2}:{b[1]:X2}:{b[2]:X2}:{b[3]:X2}";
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
            if (addr.Equals(System.Net.IPAddress.IPv6Loopback)) return true;
            if ((bytes[0] & 0xFE) == 0xFC) return true;
            if (bytes[0] == 0xFE && (bytes[1] & 0xC0) == 0x80) return true;
        }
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
                    UnifiDeviceId = d.Id,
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

            // Build map from UniFi device ID → MAC for resolving UplinkDeviceId on clients
            var unifiDeviceIdToMac = apiDevices
                .Where(d => d.Id != null && d.MacAddress != null)
                .ToDictionary(d => d.Id!, d => d.MacAddress!.ToUpperInvariant());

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

                    if (detail != null) ApplyUnifiDetail(unified, detail, isWired, unifiDeviceIdToMac);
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
                    if (detail != null) ApplyUnifiDetail(newClient, detail, isWired, unifiDeviceIdToMac);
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
                    // Cached: this runs every poll, and an uncached lookup per probe made the
                    // latency targets the most-resolved names in the router's DNS log
                    var addresses = await CachedDnsResolver.ResolveAsync(host.Host, ct);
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

    private static void ApplyUnifiDetail(Client client, UnifiApiService.ClientDetailApiModel detail, bool isWired, Dictionary<string, string> unifiDeviceIdToMac)
    {
        client.Rssi = detail.Rssi;
        client.Signal = detail.Signal;
        client.UptimeSeconds = detail.Uptime;

        // Resolve UplinkDeviceId (UniFi device ID) → MAC of the AP/switch the client is connected to
        if (detail.UplinkDeviceId != null && unifiDeviceIdToMac.TryGetValue(detail.UplinkDeviceId, out var uplinkMac))
            client.UplinkDeviceMac = uplinkMac;
        else
            client.UplinkDeviceMac = null;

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

    /// <summary>Destination address of every conntrack row, parsed the same way the connection loop does.</summary>
    public static IEnumerable<string> ConnectionDestinationIps(IEnumerable<Dictionary<string, string>> connections)
    {
        foreach (var conn in connections)
        {
            if (!conn.TryGetValue("dst-address", out var raw)) continue;
            var ip = conn.ContainsKey("dst-port") ? raw : ParseAddress(raw).Ip;
            if (ip != null) yield return ip;
        }
    }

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
}
