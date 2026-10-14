using System.Net;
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
            .Select(d => new TopologyNodeDto(d.Id, d.Name, d.Host, d.DeviceType.ToString(), d.Status.ToString(), d.Model, false))
            .ToListAsync();

        // Include UniFi devices as nodes
        var unifiDevices = await db.UnifiDevices
            .Select(d => new TopologyNodeDto(
                Guid.Parse($"00000000-0000-0000-0000-{d.Id:x12}"),
                d.Name ?? d.Mac, d.Ip ?? "", d.DeviceType ?? "UniFi", d.Status, d.Model, false))
            .ToListAsync();

        var links = await db.TopologyLinks
            .Select(l => new TopologyLinkDto(
                l.DeviceId, l.LocalInterface,
                l.RemoteDeviceId, l.RemoteIdentity, l.RemoteIp,
                l.RemoteInterface, l.RemotePlatform, l.LastSeenAt))
            .ToListAsync();

        // All known node IDs
        var allNodes = devices.Concat(unifiDevices).ToList();
        var knownIds = new HashSet<Guid>(allNodes.Select(n => n.Id));
        var resolveNeighbor = BuildNeighborResolver(allNodes);

        // Synthesize nodes for unmatched LLDP/CDP neighbors.
        // Key on identity+platform (not IP) so IPv4 and IPv6 entries for the
        // same physical device merge into a single discovered node.
        foreach (var link in links)
        {
            if (link.TargetDeviceId != null && knownIds.Contains(link.TargetDeviceId.Value))
                continue;

            // The poller only matches by Host IP / base MAC, which misses devices added by
            // hostname, neighbors reported via link-local IPv6, and all UniFi devices.
            if (resolveNeighbor(link.RemoteIp, link.RemoteIdentity) is { } existingId)
            {
                link.ResolvedTargetId = existingId;
                continue;
            }

            // Identity-based key (IP-agnostic) so the same device seen via v4 and v6 merges
            var key = $"neighbor:{link.RemoteIdentity ?? link.RemoteIp ?? ""}:{link.RemotePlatform ?? ""}";
            var neighborId = DeterministicGuid(key);

            if (knownIds.Add(neighborId))
            {
                var deviceType = GuessDeviceType(link.RemotePlatform, link.RemoteIdentity);
                allNodes.Add(new TopologyNodeDto(
                    neighborId,
                    link.RemoteIdentity ?? link.RemoteIp ?? "Unknown",
                    link.RemoteIp ?? "",
                    deviceType,
                    "Online",
                    link.RemotePlatform,
                    true));
            }

            // Point the link at the synthesized (or already-existing) node
            link.ResolvedTargetId = neighborId;
        }

        // Add Internet gateway node if any device has role Router
        var hasRouter = allNodes.Any(n => n.DeviceType is "RouterOsRouter" or "Router");
        if (hasRouter)
        {
            var internetId = Guid.Parse("ffffffff-ffff-ffff-ffff-ffffffffffff");
            allNodes.Insert(0, new TopologyNodeDto(internetId, "Internet", "", "Internet", "Online", null, false));
        }

        // ── Deduplicate LLDP links ──
        // LLDP on VLAN interfaces sees all neighbors on the VLAN, not just
        // directly connected ones. When multiple sources see the same target,
        // keep only the best link per (source, target) pair, preferring
        // physical interfaces (ether/sfp) over VLAN interfaces.
        var deviceTypeByIdPre = allNodes.ToDictionary(n => n.Id, n => n.DeviceType);
        var bestLinkPerTarget = new Dictionary<Guid, TopologyLinkDto>(); // effectiveTargetId → best link
        var physicalPrefixes = new[] { "ether", "sfp", "qsfp", "combo", "bond" };

        foreach (var link in links)
        {
            var targetId = link.EffectiveTargetId;
            if (targetId == null) continue;

            // Skip self-links (device sees itself on VLAN)
            if (link.SourceDeviceId == targetId) continue;

            if (!bestLinkPerTarget.TryGetValue(targetId.Value, out var existing))
            {
                bestLinkPerTarget[targetId.Value] = link;
                continue;
            }

            // Prefer physical interface links over VLAN links
            bool curIsPhysical = physicalPrefixes.Any(p => link.LocalInterface.StartsWith(p, StringComparison.OrdinalIgnoreCase));
            bool existIsPhysical = physicalPrefixes.Any(p => existing.LocalInterface.StartsWith(p, StringComparison.OrdinalIgnoreCase));

            if (curIsPhysical && !existIsPhysical)
            {
                bestLinkPerTarget[targetId.Value] = link;
            }
            else if (!curIsPhysical && !existIsPhysical)
            {
                // Both VLAN-based: prefer switch source over router source
                var existType = deviceTypeByIdPre.GetValueOrDefault(existing.SourceDeviceId, "");
                var curType = deviceTypeByIdPre.GetValueOrDefault(link.SourceDeviceId, "");
                if (existType.Contains("Router", StringComparison.OrdinalIgnoreCase)
                    && curType.Contains("Switch", StringComparison.OrdinalIgnoreCase))
                {
                    bestLinkPerTarget[targetId.Value] = link;
                }
            }
        }

        // Also keep links whose targets are null (unresolved) and physical
        // inter-device links that aren't in the per-target map
        var deduped = new List<TopologyLinkDto>();
        var keptTargets = new HashSet<Guid>(bestLinkPerTarget.Keys);
        foreach (var link in links)
        {
            var targetId = link.EffectiveTargetId;
            if (targetId == null)
            {
                deduped.Add(link);
                continue;
            }
            if (link.SourceDeviceId == targetId) continue; // drop self-links
            if (bestLinkPerTarget.TryGetValue(targetId.Value, out var best) && link == best)
            {
                deduped.Add(link);
            }
        }
        links = deduped;

        // ── ARP-inferred device-to-device links ──
        // For managed devices with no LLDP/CDP topology links (e.g. TP-Link switches),
        // infer their upstream device from ARP: find which other device sees this device's
        // MAC, preferring the most downstream (switch > router).
        var arpEntries = await db.ArpEntries
            .Where(a => a.IsComplete)
            .ToListAsync();

        var allDeviceMacs = await db.Devices
            .Where(d => d.MacAddress != null)
            .Select(d => new { d.Id, Mac = d.MacAddress!.ToUpper() })
            .ToListAsync();
        var macToDeviceId = allDeviceMacs.ToDictionary(d => d.Mac, d => d.Id);

        // Collect device IDs that already have at least one LLDP link (as source or target)
        var devicesWithLinks = new HashSet<Guid>();
        foreach (var link in links)
        {
            devicesWithLinks.Add(link.SourceDeviceId);
            if (link.EffectiveTargetId != null) devicesWithLinks.Add(link.EffectiveTargetId.Value);
        }

        var deviceTypeById = allNodes.ToDictionary(n => n.Id, n => n.DeviceType);

        // For each managed device without LLDP links, find who sees its MAC via ARP
        foreach (var dm in allDeviceMacs)
        {
            if (devicesWithLinks.Contains(dm.Id)) continue; // already has LLDP links

            // Find ARP entries from OTHER devices that contain this device's MAC
            var candidates = arpEntries
                .Where(a => a.MacAddress == dm.Mac && a.DeviceId != dm.Id)
                .ToList();
            if (candidates.Count == 0) continue;

            // Prefer the most downstream device: switch > router
            var best = candidates[0];
            foreach (var c in candidates.Skip(1))
            {
                var bestType = deviceTypeById.GetValueOrDefault(best.DeviceId, "");
                var cType = deviceTypeById.GetValueOrDefault(c.DeviceId, "");
                if (bestType.Contains("Router", StringComparison.OrdinalIgnoreCase)
                    && cType.Contains("Switch", StringComparison.OrdinalIgnoreCase))
                    best = c;
            }

            links.Add(new TopologyLinkDto(
                best.DeviceId,
                best.Interface ?? "",
                dm.Id,
                null, null, null, null,
                DateTime.UtcNow));
            devicesWithLinks.Add(dm.Id);
        }

        // ── Connected clients as leaf nodes ──
        var connectedClients = await db.Clients
            .Where(c => c.IsConnected)
            .ToListAsync();

        // Prefer the most downstream device (switch > router) per MAC
        var arpByMac = new Dictionary<string, Models.ArpEntry>();
        foreach (var arp in arpEntries.Where(a => knownIds.Contains(a.DeviceId)))
        {
            if (!arpByMac.TryGetValue(arp.MacAddress, out var existing))
            {
                arpByMac[arp.MacAddress] = arp;
            }
            else
            {
                var existingType = deviceTypeById.GetValueOrDefault(existing.DeviceId, "");
                var newType = deviceTypeById.GetValueOrDefault(arp.DeviceId, "");
                if (existingType.Contains("Router", StringComparison.OrdinalIgnoreCase)
                    && newType.Contains("Switch", StringComparison.OrdinalIgnoreCase))
                    arpByMac[arp.MacAddress] = arp;
            }
        }

        // Build a map of (routerId, routerInterface) → downstream switch ID.
        // This uses two sources:
        // 1. Topology links from LLDP/CDP neighbor discovery
        // 2. ARP entries — if a router sees a known switch's MAC on an interface,
        //    that switch is downstream on that interface (handles switches without
        //    LLDP like TP-Link Easy Smart).
        var switchDeviceIds = new HashSet<Guid>(
            allNodes.Where(n => n.DeviceType.Contains("Switch", StringComparison.OrdinalIgnoreCase))
                    .Select(n => n.Id));
        var routerIfaceToSwitch = new Dictionary<(Guid routerId, string iface), Guid>();

        // Source 1: LLDP/CDP topology links (router → switch)
        foreach (var link in links)
        {
            var targetId = link.EffectiveTargetId;
            if (targetId == null) continue;
            if (!switchDeviceIds.Contains(targetId.Value)) continue;
            var key = (link.SourceDeviceId, link.LocalInterface);
            routerIfaceToSwitch.TryAdd(key, targetId.Value);
        }

        // Source 2: ARP — router sees switch's management IP/MAC on an interface
        foreach (var arp in arpEntries)
        {
            if (string.IsNullOrEmpty(arp.Interface)) continue;
            if (!macToDeviceId.TryGetValue(arp.MacAddress, out var targetDeviceId)) continue;
            if (!switchDeviceIds.Contains(targetDeviceId)) continue;
            var key = (arp.DeviceId, arp.Interface);
            routerIfaceToSwitch.TryAdd(key, targetDeviceId);
        }

        // Build a MAC → node ID map for UniFi devices (APs, switches) so we can
        // resolve UplinkDeviceMac on clients to the correct topology node.
        var unifiMacToNodeId = new Dictionary<string, Guid>(StringComparer.OrdinalIgnoreCase);
        var unifiDeviceMacs = await db.UnifiDevices
            .Select(d => new { d.Id, d.Mac })
            .ToListAsync();
        foreach (var ud in unifiDeviceMacs)
        {
            var nodeId = Guid.Parse($"00000000-0000-0000-0000-{ud.Id:x12}");
            if (knownIds.Contains(nodeId))
                unifiMacToNodeId.TryAdd(ud.Mac.ToUpperInvariant(), nodeId);
        }
        // Also include Mikrotik devices by MAC for completeness
        foreach (var dm in allDeviceMacs)
            unifiMacToNodeId.TryAdd(dm.Mac, dm.Id);

        // Also include UniFi device MACs so they're excluded from client nodes too
        var unifiDeviceMacSet = new HashSet<string>(
            unifiDeviceMacs.Select(d => d.Mac.ToUpperInvariant()),
            StringComparer.OrdinalIgnoreCase);

        // ── ARP-inferred links for UniFi devices (APs/switches) ──
        // UniFi devices typically don't have LLDP links. Infer their upstream
        // from ARP like we do for TP-Link switches — find which device sees the
        // UniFi device's MAC and link them.
        foreach (var ud in unifiDeviceMacs)
        {
            var nodeId = Guid.Parse($"00000000-0000-0000-0000-{ud.Id:x12}");
            if (!knownIds.Contains(nodeId)) continue;
            if (devicesWithLinks.Contains(nodeId)) continue;

            var udMacUpper = ud.Mac.ToUpperInvariant();
            var candidates = arpEntries
                .Where(a => a.MacAddress == udMacUpper && knownIds.Contains(a.DeviceId) && a.DeviceId != nodeId)
                .ToList();
            if (candidates.Count == 0) continue;

            // Prefer the most downstream device: switch > router
            var best = candidates[0];
            foreach (var c in candidates.Skip(1))
            {
                var bestType = deviceTypeById.GetValueOrDefault(best.DeviceId, "");
                var cType = deviceTypeById.GetValueOrDefault(c.DeviceId, "");
                if (bestType.Contains("Router", StringComparison.OrdinalIgnoreCase)
                    && cType.Contains("Switch", StringComparison.OrdinalIgnoreCase))
                    best = c;
            }

            links.Add(new TopologyLinkDto(
                best.DeviceId,
                best.Interface ?? "",
                nodeId,
                null, null, null, null,
                DateTime.UtcNow));
            devicesWithLinks.Add(nodeId);
        }

        // ── Layer-2 placement from bridge forwarding tables ──
        // Every bridge on the path learns a client's MAC, but only one learns it on a port that doesn't
        // lead to another known node: that is the port the client is plugged into.
        var bridgeHosts = (await db.BridgeHostEntries.AsNoTracking().ToListAsync())
            .Where(b => knownIds.Contains(b.DeviceId))
            .ToList();
        var fdbByMac = bridgeHosts.ToLookup(b => b.MacAddress, StringComparer.OrdinalIgnoreCase);
        var managedIds = devices.Select(d => d.Id).ToHashSet();
        var portPeer = new Dictionary<(Guid DeviceId, string Port), Guid>();
        foreach (var link in links)
        {
            if (link.EffectiveTargetId is { } target && link.LocalInterface != "")
                portPeer.TryAdd((link.SourceDeviceId, link.LocalInterface), target);
        }
        foreach (var host in bridgeHosts)
        {
            if (unifiMacToNodeId.TryGetValue(host.MacAddress, out var infraId) && infraId != host.DeviceId)
                portPeer.TryAdd((host.DeviceId, host.Interface), infraId);
        }

        (Guid Parent, string Port, int? VlanId)? LocateByBridgeTable(string mac)
        {
            var entries = fdbByMac[mac].ToList();
            if (entries.Count == 0) return null;
            var vlanId = entries.Select(e => e.VlanId).FirstOrDefault(v => v != null);

            var edge = entries.FirstOrDefault(e => !portPeer.ContainsKey((e.DeviceId, e.Interface)));
            if (edge != null) return (edge.DeviceId, edge.Interface, edge.VlanId ?? vlanId);

            // Only seen towards other nodes: it sits behind an unmanaged one (e.g. an AP), or a
            // managed one that has already aged it out of its own table.
            var peers = entries.Select(e => portPeer[(e.DeviceId, e.Interface)]).ToList();
            var unmanagedPeer = peers.FirstOrDefault(p => !managedIds.Contains(p));
            return (unmanagedPeer != Guid.Empty ? unmanagedPeer : peers[0], "", vlanId);
        }

        var edgeClients = new List<(Guid NodeId, string Mac, TopologyLinkDto Link)>();
        foreach (var client in connectedClients)
        {
            // Skip clients whose MAC matches a known managed device (already a node)
            var clientMacUpper = client.MacAddress.ToUpperInvariant();
            if (macToDeviceId.ContainsKey(clientMacUpper)) continue;
            if (unifiDeviceMacSet.Contains(clientMacUpper)) continue;
            var clientNodeId = DeterministicGuid($"client:{client.MacAddress}");
            if (!knownIds.Add(clientNodeId)) continue;

            var location = LocateByBridgeTable(clientMacUpper);
            allNodes.Add(new TopologyNodeDto(
                clientNodeId,
                client.DisplayName ?? client.Hostname ?? client.MacAddress,
                client.IpAddress ?? "",
                "Client",
                "Online",
                null,
                false,
                client.Icon,
                client.MacVendor,
                location?.VlanId));

            // Priority 1: UniFi UplinkDeviceMac — client is connected to a specific AP/switch
            if (!string.IsNullOrEmpty(client.UplinkDeviceMac)
                && unifiMacToNodeId.TryGetValue(client.UplinkDeviceMac, out var uplinkNodeId))
            {
                links.Add(new TopologyLinkDto(
                    uplinkNodeId,
                    "",
                    clientNodeId,
                    null, null, null, null,
                    client.LastSeenAt));
            }
            // Priority 2: the bridge port the MAC was learned on
            else if (location is { } loc)
            {
                var link = new TopologyLinkDto(
                    loc.Parent,
                    loc.Port,
                    clientNodeId,
                    null, null, null, null,
                    client.LastSeenAt);
                links.Add(link);
                if (loc.Port != "") edgeClients.Add((clientNodeId, clientMacUpper, link));
            }
            else if (arpByMac.TryGetValue(client.MacAddress, out var arp))
            {
                var parentDeviceId = arp.DeviceId;
                var parentIface = arp.Interface ?? "";

                // Priority 2: If the client is on a router interface that connects to a downstream
                // switch, re-parent the client under that switch instead.
                if (!string.IsNullOrEmpty(arp.Interface)
                    && deviceTypeById.GetValueOrDefault(arp.DeviceId, "").Contains("Router", StringComparison.OrdinalIgnoreCase)
                    && routerIfaceToSwitch.TryGetValue((arp.DeviceId, arp.Interface), out var downstreamSwitch))
                {
                    parentDeviceId = downstreamSwitch;
                    parentIface = ""; // port unknown for switches without MAC table
                }

                links.Add(new TopologyLinkDto(
                    parentDeviceId,
                    parentIface,
                    clientNodeId,
                    null, null, null, null,
                    client.LastSeenAt));
            }
        }

        // ── Hypervisors ──
        // VM MAC prefixes on a port mean a hypervisor sits behind it. The one MAC from a real NIC
        // vendor is the host itself; everything else on the port hangs under it.
        foreach (var port in edgeClients.GroupBy(c => (c.Link.SourceDeviceId, c.Link.LocalInterface)))
        {
            if (!port.Any(c => IsVmMac(c.Mac))) continue;
            var hosts = port.Where(c => !IsVmMac(c.Mac) && !IsLocallyAdministeredMac(c.Mac)).ToList();
            if (hosts.Count > 1) continue;

            var (parentId, portName) = port.Key;
            var fallbackName = PortDescription(portName) ?? "Hypervisor";
            Guid hostId;
            if (hosts.Count == 1)
            {
                hostId = hosts[0].NodeId;
                var index = allNodes.FindIndex(n => n.Id == hostId);
                var host = allNodes[index];
                var hasName = !string.Equals(host.Name, hosts[0].Mac, StringComparison.OrdinalIgnoreCase);
                allNodes[index] = host with { DeviceType = "Hypervisor", Name = hasName ? host.Name : fallbackName };
            }
            else
            {
                hostId = DeterministicGuid($"hypervisor:{parentId}:{portName}");
                allNodes.Add(new TopologyNodeDto(hostId, fallbackName, "", "Hypervisor", "Online", null, false));
                links.Add(new TopologyLinkDto(parentId, portName, hostId, null, null, null, null, DateTime.UtcNow));
            }

            foreach (var vm in port.Where(c => c.NodeId != hostId))
            {
                vm.Link.SourceDeviceId = hostId;
                vm.Link.LocalInterface = "";
            }
        }

        // ── VLANs carried by each port ──
        var vlanRows = await db.DeviceVlans.AsNoTracking().OrderBy(v => v.VlanId).ToListAsync();
        var portVlans = new Dictionary<(Guid DeviceId, string Port), (List<int> Tagged, List<int> Untagged)>();
        foreach (var vlan in vlanRows)
        {
            foreach (var port in vlan.TaggedPorts.Split(',', StringSplitOptions.RemoveEmptyEntries))
                PortVlans(vlan.DeviceId, port).Tagged.Add(vlan.VlanId);
            foreach (var port in vlan.UntaggedPorts.Split(',', StringSplitOptions.RemoveEmptyEntries))
                PortVlans(vlan.DeviceId, port).Untagged.Add(vlan.VlanId);
        }
        foreach (var link in links)
        {
            if (!portVlans.TryGetValue((link.SourceDeviceId, link.LocalInterface), out var pv)) continue;
            link.TaggedVlans = pv.Tagged;
            link.UntaggedVlans = pv.Untagged;
        }
        var vlanNames = vlanRows
            .Where(v => v.Name != null)
            .GroupBy(v => v.VlanId)
            .Select(g => new TopologyVlanDto(g.Key, g.First().Name!))
            .ToList();

        return Ok(new TopologyDto(allNodes, links, vlanNames));

        (List<int> Tagged, List<int> Untagged) PortVlans(Guid deviceId, string port) =>
            portVlans.TryGetValue((deviceId, port), out var existing)
                ? existing
                : portVlans[(deviceId, port)] = ([], []);
    }

    /// <summary>
    /// Matches an LLDP/CDP neighbor to a known node by IP, then by identity vs. node name/host.
    /// Names are compared ignoring case and punctuation ("FirstFloor" == "First Floor"), and a bare
    /// name matches the first label of an FQDN ("sw01" == "sw01.example.com", but not
    /// "sw01.other.example"). Ambiguous names never match.
    /// </summary>
    private static Func<string?, string?, Guid?> BuildNeighborResolver(IEnumerable<TopologyNodeDto> nodes)
    {
        var byIp = new Dictionary<string, Guid>(StringComparer.OrdinalIgnoreCase);
        var byName = new Dictionary<string, Guid?>();

        void AddName(string? name, Guid id)
        {
            foreach (var key in NameKeys(name))
            {
                if (byName.TryGetValue(key, out var existing) && existing != id)
                    byName[key] = null;
                else
                    byName[key] = id;
            }
        }

        foreach (var node in nodes)
        {
            if (IPAddress.TryParse(node.Host, out _))
                byIp.TryAdd(node.Host, node.Id);
            else
                AddName(node.Host, node.Id);
            AddName(node.Name, node.Id);
        }

        return (ip, identity) =>
        {
            if (!string.IsNullOrEmpty(ip) && byIp.TryGetValue(ip, out var ipMatch))
                return ipMatch;
            foreach (var key in LookupKeys(identity))
            {
                if (byName.TryGetValue(key, out var nameMatch))
                    return nameMatch;
            }
            return null;
        };
    }

    // "full:" keys hold whole names; "label:" keys hold the first label of FQDNs
    private static IEnumerable<string> NameKeys(string? name)
    {
        if (string.IsNullOrWhiteSpace(name)) yield break;
        yield return $"full:{NormalizeName(name)}";
        if (FirstLabel(name) is { } label) yield return $"label:{label}";
    }

    private static IEnumerable<string> LookupKeys(string? identity)
    {
        if (string.IsNullOrWhiteSpace(identity)) yield break;
        var full = NormalizeName(identity);
        yield return $"full:{full}";
        if (FirstLabel(identity) is { } label)
            yield return $"full:{label}";
        else
            yield return $"label:{full}";
    }

    private static string? FirstLabel(string name)
    {
        var dot = name.IndexOf('.');
        return dot > 0 && !IPAddress.TryParse(name, out _) ? NormalizeName(name[..dot]) : null;
    }

    private static string NormalizeName(string name) =>
        new(name.Where(char.IsLetterOrDigit).Select(char.ToLowerInvariant).ToArray());

    // OUIs hypervisors assign to virtual NICs
    private static readonly string[] VmMacPrefixes =
    [
        "BC:24:11",                                     // Proxmox VE
        "00:50:56", "00:0C:29", "00:05:69", "00:1C:14", // VMware
        "00:15:5D",                                     // Hyper-V
        "00:16:3E",                                     // Xen
        "52:54:00",                                     // QEMU/KVM (libvirt)
        "08:00:27",                                     // VirtualBox
        "00:1C:42",                                     // Parallels
    ];

    private static bool IsVmMac(string mac) => VmMacPrefixes.Any(p => mac.StartsWith(p, StringComparison.OrdinalIgnoreCase));

    // Second-least-significant bit of the first octet: randomized / hand-assigned MACs
    private static bool IsLocallyAdministeredMac(string mac) =>
        mac.Length >= 2 && (Convert.ToByte(mac[..2], 16) & 0x02) != 0;

    /// <summary>The admin's description in a renamed port, e.g. "pve01" from "sfp-sfpplus10-pve01".</summary>
    private static string? PortDescription(string port)
    {
        var match = System.Text.RegularExpressions.Regex.Match(port, @"^.*?\d+-(?<name>[A-Za-z].*)$");
        return match.Success ? match.Groups["name"].Value : null;
    }

    private static Guid DeterministicGuid(string input)
    {
        var hash = System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(input));
        // Use first 16 bytes, set version 5 (name-based SHA) bits
        hash[6] = (byte)((hash[6] & 0x0F) | 0x50);
        hash[8] = (byte)((hash[8] & 0x3F) | 0x80);
        return new Guid(hash.AsSpan(0, 16));
    }

    private static string GuessDeviceType(string? platform, string? identity)
    {
        // Whole tokens only: substrings misfire on names like "appeldorn" ("ap") or "herb" ("rb")
        var tokens = $"{platform} {identity}".ToLowerInvariant()
            .Split((char[])[' ', '.', ',', '-', '_', '/'], StringSplitOptions.RemoveEmptyEntries);
        bool Any(params string[] prefixes) => tokens.Any(t => prefixes.Any(p => t == p || (p.EndsWith('*') && t.StartsWith(p[..^1]))));

        if (Any("switch", "css*", "crs*", "usw*"))
            return "Switch";
        if (Any("ap", "cap", "wap", "wifi", "uap*", "u6*", "u7*"))
            return "AccessPoint";
        if (Any("router", "ccr*", "rb*", "hex", "gw*"))
            return "Router";
        return "Unknown";
    }
}

public record TopologyNodeDto(Guid Id, string Name, string Host, string DeviceType, string Status, string? Model, bool IsDiscovered, string? Icon = null, string? MacVendor = null, int? VlanId = null);

public class TopologyLinkDto
{
    public TopologyLinkDto(Guid sourceDeviceId, string localInterface, Guid? targetDeviceId, string? remoteIdentity, string? remoteIp, string? remoteInterface, string? remotePlatform, DateTime lastSeenAt)
    {
        SourceDeviceId = sourceDeviceId;
        LocalInterface = localInterface;
        TargetDeviceId = targetDeviceId;
        RemoteIdentity = remoteIdentity;
        RemoteIp = remoteIp;
        RemoteInterface = remoteInterface;
        RemotePlatform = remotePlatform;
        LastSeenAt = lastSeenAt;
    }

    public Guid SourceDeviceId { get; set; }
    public string LocalInterface { get; set; }
    public Guid? TargetDeviceId { get; set; }
    public string? RemoteIdentity { get; set; }
    public string? RemoteIp { get; set; }
    public string? RemoteInterface { get; set; }
    public string? RemotePlatform { get; set; }
    public DateTime LastSeenAt { get; set; }

    /// <summary>VLANs the local port carries tagged / untagged.</summary>
    public List<int>? TaggedVlans { get; set; }
    public List<int>? UntaggedVlans { get; set; }

    /// <summary>The local side is a WireGuard tunnel rather than a cable.</summary>
    public bool IsVpn =>
        LocalInterface.StartsWith("wg-", StringComparison.OrdinalIgnoreCase)
        || LocalInterface.StartsWith("wireguard-", StringComparison.OrdinalIgnoreCase);

    /// <summary>Set when a discovered node is synthesized for an unmatched neighbor.</summary>
    [System.Text.Json.Serialization.JsonIgnore]
    public Guid? ResolvedTargetId { get; set; }

    public Guid? EffectiveTargetId => ResolvedTargetId ?? TargetDeviceId;
}

public record TopologyVlanDto(int Id, string Name);

public record TopologyDto(List<TopologyNodeDto> Nodes, List<TopologyLinkDto> Links, List<TopologyVlanDto> Vlans);
