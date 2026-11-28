using System.Collections.Concurrent;
using System.Net.Sockets;
using Microsoft.Extensions.Logging;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services.Polling;

/// <summary>
/// Polls Mikrotik RouterOS devices (both routers and CRS switches running RouterOS).
/// Manages persistent TCP connections to the RouterOS API.
/// </summary>
public sealed class RouterOsPoller : IDevicePoller
{
    private static readonly TimeSpan ConnectTimeout = TimeSpan.FromSeconds(60);
    private static readonly TimeSpan LivenessProbeAfter = TimeSpan.FromSeconds(30);

    // Only the default routes matter here; filtering on the router keeps BGP/OSPF tables off the wire
    private const string DefaultRoute4Query = "?dst-address=0.0.0.0/0";
    private const string DefaultRoute6Query = "?dst-address=::/0";

    private static readonly HashSet<string> LanInterfaceTypes = new(StringComparer.OrdinalIgnoreCase)
    {
        "ether", "bridge", "vlan", "bonding", "slave"
    };

    private readonly ConcurrentDictionary<Guid, RouterOsClient> _persistentClients = new();
    private readonly ILogger<RouterOsPoller> _logger;

    public RouterOsPoller(ILogger<RouterOsPoller> logger)
    {
        _logger = logger;
    }

    public bool CanPoll(Device device) =>
        device.DeviceType is DeviceType.RouterOsRouter or DeviceType.RouterOsSwitch;

    public async Task<DevicePollResult> PollAsync(DevicePollContext context, CancellationToken ct)
    {
        var device = context.Device;
        var client = await GetOrConnectAsync(device, context.DecryptedPassword, ct);

        // System info
        var (cpu, memUsed, memTotal, uptime, model, firmware, serial, mac) = await PollSystemInfoAsync(client, device, ct);

        // LAN interfaces
        var lanInterfaces = await FetchLanInterfacesAsync(client, device, ct);

        // Own IPs
        var ownIps = await FetchRouterOwnIpsAsync(client, ct);

        // ARP / MAC table
        var (arpEntries, unresolvedArpIps) = await PollArpEntriesAsync(client, device, lanInterfaces, ownIps, context.KnownMacIps, ct);

        // DHCP hostnames
        var dhcpLeases = await FetchDhcpHostnamesAsync(client, ct);

        // LLDP/CDP neighbors, forwarding table and VLAN layout (topology only)
        List<PolledNeighbor> neighbors = [];
        List<PolledBridgeHost> bridgeHosts = [];
        List<PolledVlan> vlans = [];
        if (context.CollectTopology)
        {
            var interfaceTypes = await FetchInterfaceTypesAsync(client, ct);
            neighbors = await PollNeighborsAsync(client, interfaceTypes, ct);
            bridgeHosts = await PollBridgeHostsAsync(client, ct);
            vlans = await PollVlansAsync(client, interfaceTypes, ct);
        }

        // WAN info (routers only)
        PolledWanInfo? wanInfo = null;
        if (device.DeviceType == DeviceType.RouterOsRouter)
            wanInfo = await PollWanInfoAsync(client, device, ct);

        return new DevicePollResult
        {
            CpuUsage = cpu,
            MemoryUsed = memUsed,
            MemoryTotal = memTotal,
            UptimeSeconds = uptime,
            Model = model,
            FirmwareVersion = firmware,
            SerialNumber = serial,
            MacAddress = mac,
            ArpEntries = arpEntries,
            UnresolvedArpIps = unresolvedArpIps,
            Neighbors = neighbors,
            BridgeHosts = bridgeHosts,
            Vlans = vlans,
            DhcpHostnames = dhcpLeases.Hostnames,
            DhcpVendorClasses = dhcpLeases.VendorClasses,
            DhcpBoundMacs = dhcpLeases.BoundMacs,
            LanInterfaces = lanInterfaces,
            OwnIpAddresses = ownIps,
            WanInfo = wanInfo,
        };
    }

    /// <summary>
    /// Gets the persistent RouterOS connection for a device.
    /// Used by the orchestrator for router-specific operations (traffic, DNS cache).
    /// </summary>
    public async Task<RouterOsClient> GetConnectionAsync(Device device, string password, CancellationToken ct)
    {
        return await GetOrConnectAsync(device, password, ct);
    }

    public void InvalidateCache(Guid? deviceId)
    {
        foreach (var (id, client) in _persistentClients)
            if (deviceId is null || id == deviceId) client.InvalidateCache();
    }

    public void DisposeConnection(Guid deviceId)
    {
        if (_persistentClients.TryRemove(deviceId, out var client))
        {
            try { client.Dispose(); } catch { /* ignore */ }
        }
    }

    public void Dispose()
    {
        foreach (var kvp in _persistentClients)
        {
            try { kvp.Value.Dispose(); } catch { /* ignore */ }
        }
        _persistentClients.Clear();
    }

    // ========== Connection Management ==========

    private async Task<RouterOsClient> GetOrConnectAsync(Device device, string password, CancellationToken ct)
    {
        if (_persistentClients.TryGetValue(device.Id, out var existing))
        {
            // Answered within the last poll or two: the connection is alive, skip the probe round trip.
            // A connection that died since then fails the poll, which disposes it (DevicePollingService).
            if (DateTime.UtcNow - existing.LastActivityUtc < LivenessProbeAfter)
                return existing;
            try
            {
                await existing.ExecuteAsync("/system/identity/print", ct);
                return existing;
            }
            catch
            {
                try { existing.Dispose(); } catch { /* ignore */ }
                _persistentClients.TryRemove(device.Id, out _);
            }
        }

        var client = await RouterOsClient.ConnectAsync(device.Host, device.Port, ConnectTimeout, ct);
        await client.LoginAsync(device.Username, password, ct);
        _persistentClients[device.Id] = client;
        return client;
    }

    // ========== System Info ==========

    private async Task<(double? Cpu, long? MemUsed, long? MemTotal, long? Uptime, string? Model, string? Firmware, string? Serial, string? Mac)>
        PollSystemInfoAsync(RouterOsClient client, Device device, CancellationToken ct)
    {
        double? cpu = null;
        long? memUsed = null, memTotal = null, uptime = null;
        string? model = null, firmware = null, serial = null, mac = null;

        var resource = await client.ExecuteSingleAsync("/system/resource/print", ct);
        if (resource != null)
        {
            if (resource.TryGetValue("cpu-load", out var cpuLoad) && double.TryParse(cpuLoad, out var cpuVal))
                cpu = cpuVal;
            if (resource.TryGetValue("free-memory", out var freeMem) && long.TryParse(freeMem, out var free) &&
                resource.TryGetValue("total-memory", out var totalMem) && long.TryParse(totalMem, out var total))
            {
                memTotal = total;
                memUsed = total - free;
            }
            if (resource.TryGetValue("uptime", out var uptimeStr))
                uptime = ParseRouterOsUptime(uptimeStr);
            if (resource.TryGetValue("board-name", out var boardName))
                model = boardName;
            if (resource.TryGetValue("version", out var version))
                firmware = version;
        }

        try
        {
            // Model and serial never change while connected; a reboot means a new connection anyway
            var routerboard = (await client.ExecuteCachedAsync("/system/routerboard/print", RouterOsReadAge.Connection, ct)).FirstOrDefault();
            if (routerboard != null)
            {
                if (routerboard.TryGetValue("serial-number", out var s)) serial = s;
                if (routerboard.TryGetValue("model", out var m)) model = m;
            }
        }
        catch { /* Not all devices support /system/routerboard */ }

        if (device.MacAddress == null)
        {
            try
            {
                var ifaces = await client.ExecuteCachedAsync("/interface/print", RouterOsReadAge.Config, ct);
                mac = ifaces
                    .Where(i => i.ContainsKey("mac-address") && i.TryGetValue("type", out var t) && t == "ether")
                    .Select(i => i["mac-address"])
                    .FirstOrDefault();
            }
            catch { }
        }

        return (cpu, memUsed, memTotal, uptime, model, firmware, serial, mac);
    }

    // ========== LAN Interfaces ==========

    private async Task<HashSet<string>> FetchLanInterfacesAsync(RouterOsClient client, Device device, CancellationToken ct)
    {
        var lanIfaces = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        // Resolve WAN interface list members (used to exclude from LAN)
        var wanIfaces = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        List<Dictionary<string, string>>? allListMembers = null;

        if (!string.IsNullOrWhiteSpace(device.WanInterfaceList))
        {
            var wanListNames = device.WanInterfaceList
                .Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
            try
            {
                allListMembers = await client.ExecuteCachedAsync("/interface/list/member/print", RouterOsReadAge.Config, ct);
                foreach (var member in allListMembers)
                {
                    if (!member.TryGetValue("list", out var list)) continue;
                    if (!wanListNames.Any(l => string.Equals(l, list, StringComparison.OrdinalIgnoreCase))) continue;
                    if (member.TryGetValue("interface", out var iface) && !string.IsNullOrWhiteSpace(iface))
                        wanIfaces.Add(iface);
                }
                if (wanIfaces.Count > 0)
                    _logger.LogDebug("WAN interfaces (from list '{Lists}'): {Interfaces}",
                        device.WanInterfaceList, string.Join(", ", wanIfaces));
            }
            catch { /* interface lists may not exist */ }
        }

        // No WAN list configured: auto-detection would otherwise treat the uplink port as LAN and
        // list the ISP's gateway as a client
        var autoWan = wanIfaces.Count == 0;
        if (autoWan)
            wanIfaces.UnionWith(await DetectWanInterfacesAsync(client, ct));

        if (!string.IsNullOrWhiteSpace(device.LanInterfaceList))
        {
            var configuredLists = device.LanInterfaceList
                .Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
            try
            {
                allListMembers ??= await client.ExecuteCachedAsync("/interface/list/member/print", RouterOsReadAge.Config, ct);
                foreach (var member in allListMembers)
                {
                    if (!member.TryGetValue("list", out var list)) continue;
                    if (!configuredLists.Any(l => string.Equals(l, list, StringComparison.OrdinalIgnoreCase))) continue;
                    if (member.TryGetValue("interface", out var iface) && !string.IsNullOrWhiteSpace(iface))
                        lanIfaces.Add(iface);
                }
            }
            catch { /* interface lists may not exist */ }

            // Remove any configured WAN interfaces that overlap; an explicit LAN list beats a guess
            if (!autoWan) lanIfaces.ExceptWith(wanIfaces);

            if (lanIfaces.Count > 0)
            {
                _logger.LogDebug("LAN interfaces (from device config '{Lists}'): {Interfaces}",
                    device.LanInterfaceList, string.Join(", ", lanIfaces));
                return lanIfaces;
            }
            _logger.LogWarning("Device {Name}: configured LAN list '{Lists}' resolved no interfaces — falling back to auto-detect",
                device.Name, device.LanInterfaceList);
        }

        try
        {
            var interfaces = await client.ExecuteCachedAsync("/interface/print", RouterOsReadAge.Config, ct);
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

        // Exclude WAN interfaces from auto-detected set — unless a guessed WAN would remove every
        // LAN interface, which means the guess is wrong (e.g. an AP whose default route is its bridge)
        var withoutWan = new HashSet<string>(lanIfaces, StringComparer.OrdinalIgnoreCase);
        withoutWan.ExceptWith(wanIfaces);
        if (withoutWan.Count > 0 || !autoWan) lanIfaces = withoutWan;
        else if (wanIfaces.Count > 0)
            _logger.LogDebug("Device {Name}: ignoring auto-detected WAN {Wan} — it would leave no LAN interfaces",
                device.Name, string.Join(", ", wanIfaces));

        _logger.LogDebug("LAN interfaces (auto-detect fallback): {Interfaces}", string.Join(", ", lanIfaces));
        return lanIfaces;
    }

    /// <summary>Queries the router for the evidence <see cref="DetectWanInterfaces"/> needs; each table is optional.</summary>
    private async Task<HashSet<string>> DetectWanInterfacesAsync(RouterOsClient client, CancellationToken ct)
    {
        async Task<List<Dictionary<string, string>>> TryFetch(string command, params string[] words)
        {
            try { return await client.ExecuteCachedAsync(command, RouterOsReadAge.Dynamic, ct, words); }
            catch { return []; } // IPv6, DHCP or PPPoE may simply not be configured
        }

        var wan = DetectWanInterfaces(
            await TryFetch("/ip/route/print", DefaultRoute4Query),
            await TryFetch("/ipv6/route/print", DefaultRoute6Query),
            await TryFetch("/ip/dhcp-client/print"),
            await TryFetch("/interface/pppoe-client/print"),
            await TryFetch("/ip/dhcp-server/print"));
        if (wan.Count > 0)
            _logger.LogDebug("WAN interfaces (auto-detected): {Interfaces}", string.Join(", ", wan));
        return wan;
    }

    /// <summary>
    /// Infers the uplink interfaces when no WAN interface list is configured: the interface of every
    /// active default route (IPv4 and IPv6), DHCP-client interfaces, and PPPoE clients together with
    /// the port they run over. An interface that serves DHCP is a LAN by definition and never counts.
    /// </summary>
    public static HashSet<string> DetectWanInterfaces(
        IEnumerable<Dictionary<string, string>> routes,
        IEnumerable<Dictionary<string, string>> routes6,
        IEnumerable<Dictionary<string, string>> dhcpClients,
        IEnumerable<Dictionary<string, string>> pppoeClients,
        IEnumerable<Dictionary<string, string>> dhcpServers)
    {
        var wan = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

        static bool IsTrue(Dictionary<string, string> row, string key) => row.TryGetValue(key, out var v) && v == "true";

        foreach (var (rows, defaultDst) in new[] { (routes, "0.0.0.0/0"), (routes6, "::/0") })
        {
            foreach (var r in rows)
            {
                if (!r.TryGetValue("dst-address", out var dst) || dst != defaultDst || !IsTrue(r, "active")) continue;
                // Only the main table describes the uplink; policy tables may route out of a LAN
                if (r.TryGetValue("routing-table", out var table) && table != "main") continue;
                var iface = r.TryGetValue("interface", out var i) && !string.IsNullOrEmpty(i) ? i
                    : r.TryGetValue("immediate-gw", out var igw) ? InterfaceFromGateway(igw)
                    : null;
                if (iface == null && r.TryGetValue("gateway", out var gw)) iface = InterfaceFromGateway(gw);
                if (!string.IsNullOrWhiteSpace(iface)) wan.Add(iface);
            }
        }

        foreach (var c in dhcpClients)
            if (!IsTrue(c, "disabled") && c.TryGetValue("interface", out var iface) && !string.IsNullOrWhiteSpace(iface))
                wan.Add(iface);

        foreach (var p in pppoeClients)
        {
            if (IsTrue(p, "disabled")) continue;
            if (p.TryGetValue("name", out var name) && !string.IsNullOrWhiteSpace(name)) wan.Add(name);
            if (p.TryGetValue("interface", out var port) && !string.IsNullOrWhiteSpace(port)) wan.Add(port);
        }

        foreach (var server in dhcpServers)
            if (!IsTrue(server, "disabled") && server.TryGetValue("interface", out var lan))
                wan.Remove(lan);

        return wan;
    }

    // ========== Own IPs ==========

    private static async Task<HashSet<string>> FetchRouterOwnIpsAsync(RouterOsClient client, CancellationToken ct)
    {
        var ownIps = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        try
        {
            var addresses = await client.ExecuteCachedAsync("/ip/address/print", RouterOsReadAge.Dynamic, ct);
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
            var addresses6 = await client.ExecuteCachedAsync("/ipv6/address/print", RouterOsReadAge.Dynamic, ct);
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

    // ========== ARP / MAC Table ==========

    private async Task<(List<PolledArpEntry> Entries, HashSet<string> UnresolvedIps)> PollArpEntriesAsync(
        RouterOsClient client, Device device,
        HashSet<string> lanInterfaces, HashSet<string> routerOwnIps,
        IReadOnlyDictionary<string, KnownMacInfo>? knownMacIps,
        CancellationToken ct)
    {
        var unresolvedIps = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        try
        {
            var arpList = await client.ExecuteAsync("/ip/arp/print", ct);

            List<Dictionary<string, string>> ndList = [];
            try { ndList = await client.ExecuteAsync("/ipv6/neighbor/print", ct); }
            catch { /* IPv6 not enabled */ }

            _logger.LogDebug("Device {Name}: raw ARP count={Arp}, raw ND count={Nd}, LAN interfaces={Lan}",
                device.Name, arpList.Count, ndList.Count, string.Join(",", lanInterfaces));

            // Best candidate per MAC: (bestIpv4, ip4Complete, ipv6s, iface, allIp4s)
            var candidates = new Dictionary<string, (string? Ip4, bool Ip4Complete, HashSet<string> Ip6s, string? Iface, HashSet<string> AllIp4s)>(StringComparer.OrdinalIgnoreCase);
            // Link-local IPv6 (fe80::) per MAC — tracked separately as they are excluded from Ip6s
            var linkLocalByMac = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);

            foreach (var arp in arpList)
            {
                if (!arp.TryGetValue("address", out var ip)) continue;
                if (IsLinkLocalIp(ip)) continue;
                if (routerOwnIps.Contains(ip)) continue;

                arp.TryGetValue("interface", out var iface);
                if (lanInterfaces.Count > 0 && (iface == null || !lanInterfaces.Contains(iface))) continue;

                // RouterOS leaves mac-address empty on rows it failed to resolve — record the IP
                // so downstream code knows it was probed and answered by nobody.
                if (!arp.TryGetValue("mac-address", out var mac) || string.IsNullOrWhiteSpace(mac))
                {
                    unresolvedIps.Add(ip);
                    continue;
                }

                var isComplete = !arp.TryGetValue("complete", out var comp) || comp != "false";

                if (!candidates.TryGetValue(mac, out var c))
                {
                    candidates[mac] = (ip, isComplete, [], iface, [ip]);
                }
                else
                {
                    c.AllIp4s.Add(ip);
                    if (isComplete && !c.Ip4Complete)
                        candidates[mac] = (ip, true, c.Ip6s, iface ?? c.Iface, c.AllIp4s);
                    // When quality is equal, keep the existing one (stable)
                }
            }

            foreach (var nd in ndList)
            {
                if (!nd.TryGetValue("address", out var ip)) continue;
                var hasMac = nd.TryGetValue("mac-address", out var mac) && !string.IsNullOrWhiteSpace(mac);
                if (IsLinkLocalIp(ip))
                {
                    // Keep the first link-local address seen for this MAC
                    if (hasMac && !linkLocalByMac.ContainsKey(mac!))
                        linkLocalByMac[mac!] = ip;
                    continue;
                }
                if (routerOwnIps.Contains(ip)) continue;

                nd.TryGetValue("interface", out var iface);
                if (lanInterfaces.Count > 0 && (iface == null || !lanInterfaces.Contains(iface))) continue;

                if (!hasMac ||
                    (nd.TryGetValue("status", out var ndStatus) && (ndStatus == "failed" || ndStatus == "noarp")))
                {
                    unresolvedIps.Add(ip);
                    continue;
                }

                if (!candidates.TryGetValue(mac!, out var c))
                {
                    candidates[mac!] = (null, false, [ip], iface, []);
                }
                else
                {
                    if (c.Ip6s.Count < 10)
                        c.Ip6s.Add(ip);
                    if (c.Iface == null && iface != null)
                        candidates[mac!] = (c.Ip4, c.Ip4Complete, c.Ip6s, iface, c.AllIp4s);
                }
            }

            // Bridge host table enrichment for switches
            var bridgeHostnames = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            if (device.DeviceType == DeviceType.RouterOsSwitch)
            {
                try
                {
                    var bridgeHosts = await client.ExecuteCachedAsync("/interface/bridge/host/print", RouterOsReadAge.Dynamic, ct);
                    foreach (var host in bridgeHosts)
                    {
                        if (!host.TryGetValue("mac-address", out var mac)) continue;
                        if (host.TryGetValue("local", out var local) && local == "true") continue;
                        if (host.TryGetValue("dynamic", out var dyn) && dyn == "false") continue;
                        if (mac.Length >= 2 && (Convert.ToByte(mac[..2], 16) & 1) != 0) continue;

                        host.TryGetValue("on-interface", out var bridgePort);

                        if (candidates.TryGetValue(mac, out var existing2) && existing2.Ip4 != null)
                        {
                            if (existing2.Iface == null && bridgePort != null)
                                candidates[mac] = (existing2.Ip4, existing2.Ip4Complete, existing2.Ip6s, bridgePort, existing2.AllIp4s);
                        }
                        else if (knownMacIps != null && knownMacIps.TryGetValue(mac.ToUpperInvariant(), out var known))
                        {
                            var ip6Set = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                            if (known.Ip6 != null)
                                foreach (var a in known.Ip6.Split(',', StringSplitOptions.RemoveEmptyEntries))
                                    ip6Set.Add(a);
                            candidates[mac] = (known.Ip4, true, ip6Set, bridgePort, [known.Ip4]);
                            if (known.Hostname != null)
                                bridgeHostnames[mac.ToUpperInvariant()] = known.Hostname;
                        }
                    }
                }
                catch (Exception ex)
                {
                    _logger.LogDebug(ex, "Device {Name}: bridge host table not available", device.Name);
                }
            }

            // Convert candidates to PolledArpEntry list
            var result = new List<PolledArpEntry>();
            foreach (var (mac, (ip4, ip4Complete, ip6s, iface, allIp4s)) in candidates)
            {
                var primaryIp = ip4 ?? ip6s.FirstOrDefault();
                if (primaryIp == null) continue;

                var ip6Csv = ip6s.Count > 0 ? string.Join(",", ip6s) : null;
                bridgeHostnames.TryGetValue(mac.ToUpperInvariant(), out var hostname);
                linkLocalByMac.TryGetValue(mac, out var linkLocal);

                result.Add(new PolledArpEntry(
                    MacAddress: mac,
                    IpAddress: primaryIp,
                    Ipv6Addresses: ip6Csv,
                    Interface: iface,
                    Hostname: hostname,
                    IsComplete: ip4 != null && ip4Complete,
                    AllIpv4Addresses: allIp4s,
                    LinkLocalIpv6: linkLocal
                ));
            }

            _logger.LogDebug("Device {Name}: {Count} ARP/ND entries ({V6} with IPv6), {Unresolved} unresolved IPs",
                device.Name, result.Count, candidates.Count(c => c.Value.Ip6s.Count > 0), unresolvedIps.Count);

            // An IP can have both a failed and a resolved row (e.g. same host on two interfaces).
            foreach (var entry in result)
            {
                foreach (var ip4 in entry.AllIpv4Addresses) unresolvedIps.Remove(ip4);
                if (entry.IpAddress != null) unresolvedIps.Remove(entry.IpAddress);
                if (entry.Ipv6Addresses != null)
                    foreach (var ip6 in entry.Ipv6Addresses.Split(',', StringSplitOptions.RemoveEmptyEntries))
                        unresolvedIps.Remove(ip6);
            }

            return (result, unresolvedIps);
        }
        catch (Exception ex)
        {
            _logger.LogWarning(ex, "Failed to fetch ARP table from {Name}", device.Name);
            return ([], unresolvedIps);
        }
    }

    // ========== DHCP Hostnames ==========

    private static async Task<DhcpLeaseIdentities> FetchDhcpHostnamesAsync(RouterOsClient client, CancellationToken ct)
    {
        try
        {
            var leases = await client.ExecuteAsync("/ip/dhcp-server/lease/print", ct);
            return ParseDhcpLeases(leases);
        }
        catch { /* Device may not have DHCP server configured */ }
        return new DhcpLeaseIdentities(
            new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase),
            new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase),
            new HashSet<string>(StringComparer.OrdinalIgnoreCase));
    }

    /// <param name="BoundMacs">MACs with a bound lease, named or not: the lease describes whoever holds the MAC right now.</param>
    public record DhcpLeaseIdentities(Dictionary<string, string> Hostnames, Dictionary<string, string> VendorClasses, HashSet<string> BoundMacs);

    /// <summary>
    /// Extracts per-MAC identity hints from DHCP leases: the client-sent host-name (falling back to
    /// the admin's lease comment) and the DHCP vendor class (option 60, e.g. "android-dhcp-14").
    /// </summary>
    public static DhcpLeaseIdentities ParseDhcpLeases(IEnumerable<Dictionary<string, string>> leases)
    {
        var hostnames = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        var vendorClasses = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        // A MAC can have several leases (e.g. a static reservation plus the dynamic one). Only a
        // bound lease describes the machine currently holding the address, so it wins over the rest.
        var boundMacs = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var lease in leases)
        {
            if (!lease.TryGetValue("mac-address", out var mac) || string.IsNullOrWhiteSpace(mac)) continue;

            // Devices with privacy settings (randomized MACs especially) often send no host-name;
            // the comment an admin put on the lease is the next best name.
            var hostname = NonBlank(lease, "host-name") ?? NonBlank(lease, "comment");
            var vendorClass = NonBlank(lease, "class-id");

            var macUpper = mac.ToUpperInvariant();
            var isBound = lease.TryGetValue("status", out var leaseStatus) &&
                string.Equals(leaseStatus, "bound", StringComparison.OrdinalIgnoreCase);

            if (boundMacs.Contains(macUpper) && !isBound) continue;
            if (isBound) boundMacs.Add(macUpper);
            // A nameless bound lease still matters: it says the previous name no longer applies
            if (hostname == null && vendorClass == null && !isBound) continue;
            if (hostname != null) hostnames[macUpper] = hostname;
            else if (isBound) hostnames.Remove(macUpper);
            if (vendorClass != null) vendorClasses[macUpper] = vendorClass;
            else if (isBound) vendorClasses.Remove(macUpper);
        }
        return new DhcpLeaseIdentities(hostnames, vendorClasses, boundMacs);

        static string? NonBlank(Dictionary<string, string> row, string key) =>
            row.TryGetValue(key, out var v) && !string.IsNullOrWhiteSpace(v) ? v.Trim() : null;
    }

    // ========== LLDP/CDP Neighbors ==========

    private static readonly HashSet<string> PhysicalInterfaceTypes = new(StringComparer.OrdinalIgnoreCase) { "ether", "wlan", "wifi" };

    private static async Task<Dictionary<string, string>> FetchInterfaceTypesAsync(RouterOsClient client, CancellationToken ct)
    {
        var types = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        try
        {
            foreach (var row in await client.ExecuteCachedAsync("/interface/print", RouterOsReadAge.Config, ct))
                if (row.TryGetValue("name", out var name) && row.TryGetValue("type", out var type))
                    types[name] = type;
        }
        catch { /* Fall back to name heuristics */ }
        return types;
    }

    private async Task<List<PolledNeighbor>> PollNeighborsAsync(RouterOsClient client, IReadOnlyDictionary<string, string> interfaceTypes, CancellationToken ct)
    {
        try
        {
            return ParseNeighbors(await client.ExecuteCachedAsync("/ip/neighbor/print", RouterOsReadAge.Dynamic, ct), interfaceTypes);
        }
        catch (Exception ex)
        {
            _logger.LogDebug(ex, "LLDP/CDP neighbor discovery failed");
            return [];
        }
    }

    /// <summary>
    /// Turns /ip/neighbor rows into one entry per physical link. RouterOS reports the local side as a
    /// chain "port,bond,bridge" (remote: "bridge/bond/port"), lists a neighbor once per LACP member, and
    /// again via MNDP/CDP on every VLAN interface it is reachable on. Those VLAN rows carry the IPv4
    /// address but say nothing about wiring, so they only contribute the address.
    /// </summary>
    public static List<PolledNeighbor> ParseNeighbors(IEnumerable<Dictionary<string, string>> rows, IReadOnlyDictionary<string, string> interfaceTypes)
    {
        var parsed = rows.Select(row =>
        {
            var chain = Get(row, "interface")?.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries) ?? [];
            var bond = chain.FirstOrDefault(c => IsType(c, "bond"));
            var physical = chain.FirstOrDefault(c => interfaceTypes.Count > 0
                ? PhysicalInterfaceTypes.Contains(interfaceTypes.GetValueOrDefault(c, ""))
                : chain.Length > 1 && c == chain[0]);
            var mac = Get(row, "mac-address")?.ToUpperInvariant();
            return new
            {
                Row = row,
                Key = Get(row, "identity") ?? mac ?? Get(row, "address") ?? "",
                Local = bond ?? physical ?? chain.FirstOrDefault() ?? "unknown",
                IsLink = bond != null || physical != null,
                Ipv4 = Get(row, "address4") ?? (Get(row, "address") is { } a && !a.Contains(':') ? a : null),
                Mac = mac,
            };
        }).ToList();

        var result = new List<PolledNeighbor>();
        foreach (var group in parsed.GroupBy(p => p.Key, StringComparer.OrdinalIgnoreCase))
        {
            var ipv4 = group.Select(p => p.Ipv4).FirstOrDefault(ip => ip != null);
            var links = group.Where(p => p.IsLink).ToList();
            var chosen = links.Count > 0
                ? links.GroupBy(p => p.Local, StringComparer.OrdinalIgnoreCase).Select(g => g.First())
                : [group.OrderBy(p => p.Ipv4 == null).First()];

            foreach (var p in chosen)
            {
                result.Add(new PolledNeighbor(
                    LocalInterface: p.Local,
                    RemoteIdentity: Get(p.Row, "identity"),
                    RemoteIp: ipv4 ?? Get(p.Row, "address6") ?? Get(p.Row, "address"),
                    RemoteInterface: RemotePort(Get(p.Row, "interface-name")),
                    RemotePlatform: Get(p.Row, "platform")?.TrimEnd(',', ' '),
                    RemoteMac: p.Mac));
            }
        }
        return result;

        bool IsType(string name, string type) => interfaceTypes.Count > 0
            ? string.Equals(interfaceTypes.GetValueOrDefault(name), type, StringComparison.OrdinalIgnoreCase)
            : name.StartsWith(type, StringComparison.OrdinalIgnoreCase);

        static string? RemotePort(string? chain)
        {
            if (string.IsNullOrWhiteSpace(chain)) return null;
            var parts = chain.Split('/', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
            return parts.FirstOrDefault(p => p.StartsWith("bond", StringComparison.OrdinalIgnoreCase)) ?? parts.LastOrDefault();
        }
    }

    // ========== Bridge forwarding table / VLANs ==========

    private async Task<List<PolledBridgeHost>> PollBridgeHostsAsync(RouterOsClient client, CancellationToken ct)
    {
        try
        {
            return ParseBridgeHosts(await client.ExecuteCachedAsync("/interface/bridge/host/print", RouterOsReadAge.Dynamic, ct));
        }
        catch (Exception ex)
        {
            _logger.LogDebug(ex, "Bridge host table not available");
            return [];
        }
    }

    /// <summary>Learned unicast MACs per bridge port and VLAN; the device's own (local) entries are dropped.</summary>
    public static List<PolledBridgeHost> ParseBridgeHosts(IEnumerable<Dictionary<string, string>> rows)
    {
        var seen = new HashSet<(string, string, int?)>();
        var result = new List<PolledBridgeHost>();
        foreach (var row in rows)
        {
            if (Get(row, "mac-address") is not { Length: 17 } mac) continue;
            if (Get(row, "local") == "true") continue;
            if ((Convert.ToByte(mac[..2], 16) & 1) != 0) continue;
            if ((Get(row, "on-interface") ?? Get(row, "interface")) is not { } port) continue;
            int? vid = int.TryParse(Get(row, "vid"), out var v) ? v : null;
            mac = mac.ToUpperInvariant();
            if (seen.Add((mac, port, vid))) result.Add(new PolledBridgeHost(mac, port, vid));
        }
        return result;
    }

    private async Task<List<PolledVlan>> PollVlansAsync(RouterOsClient client, IReadOnlyDictionary<string, string> interfaceTypes, CancellationToken ct)
    {
        List<Dictionary<string, string>> bridgeVlans = [], vlanInterfaces = [];
        try { bridgeVlans = await client.ExecuteCachedAsync("/interface/bridge/vlan/print", RouterOsReadAge.Config, ct); }
        catch (Exception ex) { _logger.LogDebug(ex, "Bridge VLAN table not available"); }
        try { vlanInterfaces = await client.ExecuteCachedAsync("/interface/vlan/print", RouterOsReadAge.Config, ct); }
        catch (Exception ex) { _logger.LogDebug(ex, "VLAN interfaces not available"); }
        return ParseVlans(bridgeVlans, vlanInterfaces, interfaceTypes);
    }

    /// <summary>
    /// Merges the bridge VLAN table (which ports carry which VLAN) with the VLAN interfaces (names, and
    /// VLANs tagged directly on a port outside any bridge, such as an ISP uplink).
    /// </summary>
    public static List<PolledVlan> ParseVlans(
        IEnumerable<Dictionary<string, string>> bridgeVlanRows,
        IEnumerable<Dictionary<string, string>> vlanInterfaceRows,
        IReadOnlyDictionary<string, string> interfaceTypes)
    {
        var ports = new SortedDictionary<int, (SortedSet<string> Tagged, SortedSet<string> Untagged)>();
        (SortedSet<string> Tagged, SortedSet<string> Untagged) For(int id) =>
            ports.TryGetValue(id, out var p) ? p : ports[id] = (new(StringComparer.OrdinalIgnoreCase), new(StringComparer.OrdinalIgnoreCase));

        // Dynamic rows are RouterOS bookkeeping (PVID 1, the bridge's own membership)
        foreach (var row in bridgeVlanRows.Where(r => Get(r, "dynamic") != "true"))
        {
            var bridge = Get(row, "bridge");
            var tagged = Split(Get(row, "current-tagged") ?? Get(row, "tagged")).Where(p => p != bridge).ToList();
            var untagged = Split(Get(row, "current-untagged") ?? Get(row, "untagged")).Where(p => p != bridge).ToList();
            foreach (var id in ExpandVlanIds(Get(row, "vlan-ids")))
            {
                var entry = For(id);
                entry.Tagged.UnionWith(tagged);
                entry.Untagged.UnionWith(untagged);
            }
        }

        var names = new Dictionary<int, string>();
        foreach (var row in vlanInterfaceRows)
        {
            if (!int.TryParse(Get(row, "vlan-id"), out var id) || Get(row, "name") is not { } name) continue;
            names.TryAdd(id, name);
            var parent = Get(row, "interface");
            var parentIsBridge = parent != null && (interfaceTypes.Count > 0
                ? string.Equals(interfaceTypes.GetValueOrDefault(parent), "bridge", StringComparison.OrdinalIgnoreCase)
                : parent.StartsWith("bridge", StringComparison.OrdinalIgnoreCase));
            if (parent != null && !parentIsBridge) For(id).Tagged.Add(parent);
            else if (!ports.ContainsKey(id)) For(id);
        }

        return ports.Select(kv => new PolledVlan(kv.Key, names.GetValueOrDefault(kv.Key), [.. kv.Value.Tagged], [.. kv.Value.Untagged])).ToList();

        static IEnumerable<string> Split(string? csv) =>
            csv?.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries) ?? [];
    }

    /// <summary>Expands "10,100,110-111" into individual VLAN IDs.</summary>
    public static IEnumerable<int> ExpandVlanIds(string? spec)
    {
        if (string.IsNullOrWhiteSpace(spec)) yield break;
        foreach (var part in spec.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
        {
            var range = part.Split('-', 2);
            if (!int.TryParse(range[0], out var start)) continue;
            var end = range.Length == 2 && int.TryParse(range[1], out var e) ? e : start;
            for (var id = start; id <= Math.Min(end, 4094); id++) yield return id;
        }
    }

    private static string? Get(Dictionary<string, string> row, string key) =>
        row.TryGetValue(key, out var v) && !string.IsNullOrWhiteSpace(v) ? v.Trim() : null;

    // ========== WAN Info ==========

    private async Task<PolledWanInfo?> PollWanInfoAsync(RouterOsClient client, Device device, CancellationToken ct)
    {
        try
        {
            string? wanIp = null, gateway = null, wanIface = null;
            long? uptimeSeconds = null;

            // Primary: find the 0.0.0.0/0 route with the lowest distance (main route wins)
            try
            {
                var routes = await client.ExecuteCachedAsync("/ip/route/print", RouterOsReadAge.Dynamic, ct, DefaultRoute4Query);
                var defaultRoute = routes
                    .Where(r =>
                        r.TryGetValue("dst-address", out var dst) && dst == "0.0.0.0/0" &&
                        r.TryGetValue("active", out var a) && a == "true")
                    .OrderBy(r =>
                        r.TryGetValue("distance", out var d) && int.TryParse(d, out var dist) ? dist : int.MaxValue)
                    .ThenBy(r =>
                        r.TryGetValue("routing-table", out var rt) && rt == "main" ? 0 : 1)
                    .FirstOrDefault();

                if (defaultRoute != null)
                {
                    if (defaultRoute.TryGetValue("gateway", out var gw))
                        gateway = gw;
                    if (defaultRoute.TryGetValue("interface", out var iface))
                        wanIface = iface;

                    // RouterOS 7 route rows have no "interface" property; the outgoing interface is
                    // encoded in "immediate-gw" as "<ip>%<interface>" (or just "%<interface>").
                    if (string.IsNullOrEmpty(wanIface) &&
                        defaultRoute.TryGetValue("immediate-gw", out var immediateGw))
                    {
                        wanIface = InterfaceFromGateway(immediateGw);
                    }

                    // If gateway is an interface name (not an IP), use it as wanIface —
                    // common for PPPoE routes (gateway=pppoe-out1)
                    if (string.IsNullOrEmpty(wanIface) && !string.IsNullOrEmpty(gateway) &&
                        !System.Net.IPAddress.TryParse(gateway, out _))
                    {
                        wanIface = InterfaceFromGateway(gateway);
                    }

                    gateway = StripInterfaceSuffix(gateway);

                    // Get the IP on that WAN interface
                    // Prefer DHCP client address on the WAN interface (most reliable for dynamic WAN)
                    if (wanIface != null)
                    {
                        try
                        {
                            var dhcpClients = await client.ExecuteCachedAsync("/ip/dhcp-client/print", RouterOsReadAge.Dynamic, ct);
                            var active = dhcpClients.FirstOrDefault(d =>
                                d.TryGetValue("status", out var s) && s == "bound" &&
                                d.TryGetValue("interface", out var di) &&
                                string.Equals(di, wanIface, StringComparison.OrdinalIgnoreCase));
                            if (active != null)
                            {
                                if (active.TryGetValue("address", out var addr))
                                {
                                    var slash = addr.IndexOf('/');
                                    wanIp = slash > 0 ? addr[..slash] : addr;
                                }
                                if (gateway == null && active.TryGetValue("gateway", out var dhcpGw))
                                    gateway = dhcpGw;
                            }
                        }
                        catch { /* No DHCP client configured */ }
                    }

                    // Fallback: get IP from address list (skip disabled entries)
                    if (wanIp == null && wanIface != null)
                    {
                        var addresses = await client.ExecuteCachedAsync("/ip/address/print", RouterOsReadAge.Dynamic, ct);
                        var wanAddr = addresses.FirstOrDefault(a =>
                            a.TryGetValue("interface", out var ai) &&
                            string.Equals(ai, wanIface, StringComparison.OrdinalIgnoreCase) &&
                            !(a.TryGetValue("disabled", out var dis) && dis == "true"));
                        if (wanAddr != null && wanAddr.TryGetValue("address", out var addrFallback))
                        {
                            var slash = addrFallback.IndexOf('/');
                            wanIp = slash > 0 ? addrFallback[..slash] : addrFallback;
                        }
                    }
                }
            }
            catch { /* route query failed */ }

            // Fallback: try the WanInterfaceList config if no route resolved
            if (wanIp == null && !string.IsNullOrWhiteSpace(device.WanInterfaceList))
            {
                try
                {
                    var wanListNames = device.WanInterfaceList
                        .Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
                    var listMembers = await client.ExecuteCachedAsync("/interface/list/member/print", RouterOsReadAge.Config, ct);
                    string? configuredWanIface = null;
                    foreach (var member in listMembers)
                    {
                        if (!member.TryGetValue("list", out var list)) continue;
                        if (!wanListNames.Any(l => string.Equals(l, list, StringComparison.OrdinalIgnoreCase))) continue;
                        if (member.TryGetValue("interface", out var iface))
                        {
                            configuredWanIface = iface;
                            break;
                        }
                    }
                    if (configuredWanIface != null)
                    {
                        wanIface = configuredWanIface;
                        var addresses = await client.ExecuteCachedAsync("/ip/address/print", RouterOsReadAge.Dynamic, ct);
                        var wanAddr = addresses.FirstOrDefault(a =>
                            a.TryGetValue("interface", out var ai) &&
                            string.Equals(ai, wanIface, StringComparison.OrdinalIgnoreCase));
                        if (wanAddr != null && wanAddr.TryGetValue("address", out var addr))
                        {
                            var slash = addr.IndexOf('/');
                            wanIp = slash > 0 ? addr[..slash] : addr;
                        }
                    }
                }
                catch { /* interface list query failed */ }
            }

            var (ipv6Address, ipv6Gateway) = await PollWanIpv6Async(client, wanIface, ct);

            if (wanIp == null && gateway == null && ipv6Address == null && ipv6Gateway == null) return null;

            // Get DNS servers (static "servers" and dynamic "dynamic-servers" from DHCP)
            string? dns1 = null, dns2 = null, dns3 = null, dns4 = null;
            try
            {
                var dnsSettings = await client.ExecuteSingleAsync("/ip/dns/print", ct);
                if (dnsSettings != null)
                {
                    var allDns = new List<string>();
                    // Static servers
                    if (dnsSettings.TryGetValue("servers", out var servers) && !string.IsNullOrWhiteSpace(servers))
                    {
                        allDns.AddRange(servers.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries));
                    }
                    // Dynamic servers (from DHCP client)
                    if (dnsSettings.TryGetValue("dynamic-servers", out var dynServers) && !string.IsNullOrWhiteSpace(dynServers))
                    {
                        allDns.AddRange(dynServers.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries));
                    }
                    if (allDns.Count > 0) dns1 = allDns[0];
                    if (allDns.Count > 1) dns2 = allDns[1];
                    if (allDns.Count > 2) dns3 = allDns[2];
                    if (allDns.Count > 3) dns4 = allDns[3];
                }
            }
            catch { /* DNS query failed */ }

            // WAN uptime: use interface running-time if available
            if (wanIface != null)
            {
                try
                {
                    var ifaces = await client.ExecuteCachedAsync("/interface/print", RouterOsReadAge.Config, ct);
                    var wanIfaceData = ifaces.FirstOrDefault(i =>
                        i.TryGetValue("name", out var n) && string.Equals(n, wanIface, StringComparison.OrdinalIgnoreCase));
                    if (wanIfaceData != null && wanIfaceData.TryGetValue("last-link-up-time", out var linkUp))
                    {
                        // last-link-up-time is an absolute time like "2024-01-15 10:30:00"
                        if (DateTime.TryParse(linkUp, out var linkUpTime))
                            uptimeSeconds = (long)(DateTime.UtcNow - linkUpTime.ToUniversalTime()).TotalSeconds;
                    }
                }
                catch { }
            }

            return new PolledWanInfo(wanIp, gateway, dns1, dns2, dns3, dns4, wanIface, uptimeSeconds,
                ipv6Address, ipv6Gateway);
        }
        catch (Exception ex)
        {
            _logger.LogDebug(ex, "Device {Name}: WAN info polling failed", device.Name);
            return null;
        }
    }

    /// <summary>
    /// Resolves the global IPv6 address and default gateway of the WAN link.
    /// Returns (null, null) when IPv6 is disabled on the device.
    /// </summary>
    private async Task<(string? Address, string? Gateway)> PollWanIpv6Async(
        RouterOsClient client, string? wanIface, CancellationToken ct)
    {
        string? ipv6Gateway = null;
        string? ipv6Iface = null;

        try
        {
            var routes = await client.ExecuteCachedAsync("/ipv6/route/print", RouterOsReadAge.Dynamic, ct, DefaultRoute6Query);
            var defaultRoute = routes
                .Where(r =>
                    r.TryGetValue("dst-address", out var dst) && dst == "::/0" &&
                    r.TryGetValue("active", out var a) && a == "true")
                .OrderBy(r =>
                    r.TryGetValue("distance", out var d) && int.TryParse(d, out var dist) ? dist : int.MaxValue)
                .FirstOrDefault();

            if (defaultRoute != null)
            {
                if (defaultRoute.TryGetValue("gateway", out var gw))
                {
                    ipv6Iface = InterfaceFromGateway(gw);
                    ipv6Gateway = StripInterfaceSuffix(gw);
                }
                if (ipv6Iface == null && defaultRoute.TryGetValue("immediate-gw", out var immediateGw))
                    ipv6Iface = InterfaceFromGateway(immediateGw);
                if (defaultRoute.TryGetValue("interface", out var iface) && !string.IsNullOrEmpty(iface))
                    ipv6Iface ??= iface;
            }
        }
        catch { /* IPv6 package disabled or route query failed */ }

        ipv6Iface ??= wanIface;

        string? ipv6Address = null;
        try
        {
            var addresses = await client.ExecuteCachedAsync("/ipv6/address/print", RouterOsReadAge.Dynamic, ct);
            var candidates = addresses.Where(a =>
                !(a.TryGetValue("link-local", out var ll) && ll == "true") &&
                !(a.TryGetValue("disabled", out var dis) && dis == "true") &&
                !(a.TryGetValue("invalid", out var inv) && inv == "true"));

            // Prefer the address on the WAN interface; otherwise any global address will do
            // (with prefix delegation the router's routable address often sits on a LAN bridge).
            var match = ipv6Iface is null
                ? null
                : candidates.FirstOrDefault(a =>
                    a.TryGetValue("interface", out var ai) &&
                    string.Equals(ai, ipv6Iface, StringComparison.OrdinalIgnoreCase));
            match ??= candidates.FirstOrDefault();

            if (match != null && match.TryGetValue("address", out var addr))
            {
                var slash = addr.IndexOf('/');
                ipv6Address = slash > 0 ? addr[..slash] : addr;
            }
        }
        catch { /* IPv6 package disabled or address query failed */ }

        return (ipv6Address, ipv6Gateway);
    }

    /// <summary>Extracts "ether1" from RouterOS gateway strings like "100.87.0.1%ether1" or "%ether1".</summary>
    private static string? InterfaceFromGateway(string? gateway)
    {
        if (string.IsNullOrEmpty(gateway)) return null;
        var pct = gateway.IndexOf('%');
        if (pct >= 0)
        {
            var name = gateway[(pct + 1)..].Trim();
            return name.Length > 0 ? name : null;
        }
        return System.Net.IPAddress.TryParse(gateway, out _) ? null : gateway.Trim();
    }

    /// <summary>Removes the "%interface" suffix RouterOS appends to link-local gateways.</summary>
    private static string? StripInterfaceSuffix(string? gateway)
    {
        if (string.IsNullOrEmpty(gateway)) return gateway;
        var pct = gateway.IndexOf('%');
        if (pct < 0) return gateway;
        var addr = gateway[..pct];
        return addr.Length > 0 ? addr : null;
    }

    // ========== Utilities ==========

    public static long ParseRouterOsUptime(string uptime)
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

    private static bool IsLinkLocalIp(string ip) => NetworkHelpers.IsLinkLocalIp(ip);
}
