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
        var physicalPrefixes = new[] { "ether", "sfp", "qsfp", "combo" };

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

        foreach (var client in connectedClients)
        {
            // Skip clients whose MAC matches a known managed device (already a node)
            var clientMacUpper = client.MacAddress.ToUpperInvariant();
            if (macToDeviceId.ContainsKey(clientMacUpper)) continue;
            if (unifiDeviceMacSet.Contains(clientMacUpper)) continue;
            var clientNodeId = DeterministicGuid($"client:{client.MacAddress}");
            if (!knownIds.Add(clientNodeId)) continue;

            allNodes.Add(new TopologyNodeDto(
                clientNodeId,
                client.DisplayName ?? client.Hostname ?? client.MacAddress,
                client.IpAddress ?? "",
                "Client",
                "Online",
                null,
                false,
                client.Icon,
                client.MacVendor));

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

        return Ok(new TopologyDto(allNodes, links));
    }

    /// <summary>
    /// Matches an LLDP/CDP neighbor to a known node by IP, then by identity vs. node name/host.
    /// Names are compared ignoring case and punctuation ("FirstFloor" == "First Floor"), and
    /// by first DNS label ("sw01.example.com" == "sw01"). Ambiguous names never match.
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
            foreach (var key in NameKeys(identity))
            {
                if (byName.TryGetValue(key, out var nameMatch))
                    return nameMatch;
            }
            return null;
        };
    }

    private static IEnumerable<string> NameKeys(string? name)
    {
        if (string.IsNullOrWhiteSpace(name)) yield break;
        var full = NormalizeName(name);
        if (full.Length > 0) yield return full;
        var dot = name.IndexOf('.');
        if (dot > 0)
        {
            var label = NormalizeName(name[..dot]);
            if (label.Length > 0 && label != full) yield return label;
        }
    }

    private static string NormalizeName(string name) =>
        new(name.Where(char.IsLetterOrDigit).Select(char.ToLowerInvariant).ToArray());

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
        var combined = $"{platform} {identity}".ToLowerInvariant();
        if (combined.Contains("switch") || combined.Contains("css") || combined.Contains("crs"))
            return "Switch";
        if (combined.Contains("ap") || combined.Contains("cap") || combined.Contains("wap") || combined.Contains("wifi"))
            return "AccessPoint";
        if (combined.Contains("router") || combined.Contains("ccr") || combined.Contains("rb"))
            return "Router";
        return "Unknown";
    }
}

public record TopologyNodeDto(Guid Id, string Name, string Host, string DeviceType, string Status, string? Model, bool IsDiscovered, string? Icon = null, string? MacVendor = null);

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

    /// <summary>Set when a discovered node is synthesized for an unmatched neighbor.</summary>
    [System.Text.Json.Serialization.JsonIgnore]
    public Guid? ResolvedTargetId { get; set; }

    public Guid? EffectiveTargetId => ResolvedTargetId ?? TargetDeviceId;
}

public record TopologyDto(List<TopologyNodeDto> Nodes, List<TopologyLinkDto> Links);
