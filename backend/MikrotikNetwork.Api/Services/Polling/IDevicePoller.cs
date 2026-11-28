using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services.Polling;

/// <summary>
/// Interface for polling network devices. Implement this to add support for new device types
/// (e.g. TP-Link switches, SwitchOS devices, etc.).
/// </summary>
public interface IDevicePoller : IDisposable
{
    /// <summary>Whether this poller can handle the given device.</summary>
    bool CanPoll(Device device);

    /// <summary>Poll the device and return all available data.</summary>
    Task<DevicePollResult> PollAsync(DevicePollContext context, CancellationToken ct);

    /// <summary>Dispose any persistent connection for the given device.</summary>
    void DisposeConnection(Guid deviceId);

    /// <summary>
    /// Drop cached reads so the next poll re-reads the device's configuration — for one device, or
    /// for every device when <paramref name="deviceId"/> is null. Pollers without a cache ignore it.
    /// </summary>
    void InvalidateCache(Guid? deviceId) { }
}

/// <summary>Context passed to a poller with everything it needs to poll a device.</summary>
public record DevicePollContext(
    Device Device,
    string DecryptedPassword,
    /// <summary>
    /// Cross-device MAC→IP mapping for switch ARP enrichment.
    /// Populated by the orchestrator from other devices' ARP tables.
    /// </summary>
    IReadOnlyDictionary<string, KnownMacInfo>? KnownMacIps = null,
    /// <summary>Neighbors, bridge hosts and VLANs only feed the topology view; skip them when it is off.</summary>
    bool CollectTopology = true
);

/// <summary>Known MAC address info from other devices (used for switch bridge host enrichment).</summary>
public record KnownMacInfo(string Ip4, string? Ip6, string? Hostname);

/// <summary>Result of polling a device — contains all data collected.</summary>
public class DevicePollResult
{
    // System info
    public double? CpuUsage { get; init; }
    public long? MemoryUsed { get; init; }
    public long? MemoryTotal { get; init; }
    public long? UptimeSeconds { get; init; }
    public string? Model { get; init; }
    public string? FirmwareVersion { get; init; }
    public string? SerialNumber { get; init; }
    public string? MacAddress { get; init; }

    // ARP / MAC table entries (deduplicated, best-candidate-selected)
    public IReadOnlyList<PolledArpEntry> ArpEntries { get; init; } = [];

    // IPs the device has an ARP/ND row for but could not resolve to a MAC ("failed").
    // The router already asked at Layer 2 and got no answer, so no host exists at these IPs.
    public IReadOnlySet<string> UnresolvedArpIps { get; init; } = new HashSet<string>();

    // LLDP/CDP neighbors (raw, before device-ID matching)
    public IReadOnlyList<PolledNeighbor> Neighbors { get; init; } = [];

    // Bridge forwarding table: which port each MAC was learned on, per VLAN
    public IReadOnlyList<PolledBridgeHost> BridgeHosts { get; init; } = [];

    // VLANs configured on the device and the ports carrying them
    public IReadOnlyList<PolledVlan> Vlans { get; init; } = [];

    // DHCP hostname enrichment (MAC → hostname)
    public IReadOnlyDictionary<string, string> DhcpHostnames { get; init; } = new Dictionary<string, string>();

    // DHCP vendor class / option 60 (MAC → class-id, e.g. "android-dhcp-14", "MSFT 5.0")
    public IReadOnlyDictionary<string, string> DhcpVendorClasses { get; init; } = new Dictionary<string, string>();

    // MACs holding a bound DHCP lease right now; a bound lease without a host-name clears the old one
    public IReadOnlySet<string> DhcpBoundMacs { get; init; } = new HashSet<string>();

    // Detected LAN interfaces
    public IReadOnlySet<string> LanInterfaces { get; init; } = new HashSet<string>();

    // IP addresses belonging to the device itself
    public IReadOnlySet<string> OwnIpAddresses { get; init; } = new HashSet<string>();

    // WAN connection info (routers only)
    public PolledWanInfo? WanInfo { get; init; }
}

/// <summary>WAN connection info polled from a router.</summary>
public record PolledWanInfo(
    string? IpAddress,
    string? Gateway,
    string? Dns1,
    string? Dns2,
    string? Dns3,
    string? Dns4,
    string? Interface,
    long? UptimeSeconds,
    /// <summary>Global (non link-local) IPv6 address on the WAN interface.</summary>
    string? Ipv6Address = null,
    /// <summary>Gateway of the active ::/0 route.</summary>
    string? Ipv6Gateway = null
);

/// <summary>A single ARP / MAC table entry discovered by the poller.</summary>
public record PolledArpEntry(
    string MacAddress,
    string? IpAddress,
    /// <summary>Comma-separated non-link-local IPv6 addresses.</summary>
    string? Ipv6Addresses,
    string? Interface,
    string? Hostname,
    bool IsComplete,
    /// <summary>All IPv4 addresses seen for this MAC (including the primary).</summary>
    IReadOnlySet<string> AllIpv4Addresses,
    /// <summary>Link-local IPv6 address (fe80::) from the ND table, if available.</summary>
    string? LinkLocalIpv6 = null
);

/// <summary>A single LLDP/CDP neighbor discovered by the poller.</summary>
public record PolledNeighbor(
    string LocalInterface,
    string? RemoteIdentity,
    string? RemoteIp,
    string? RemoteInterface,
    string? RemotePlatform,
    string? RemoteMac
);

/// <summary>A MAC learned on a bridge port.</summary>
public record PolledBridgeHost(string MacAddress, string Interface, int? VlanId);

/// <summary>A VLAN and the ports carrying it tagged/untagged.</summary>
public record PolledVlan(int VlanId, string? Name, IReadOnlyList<string> TaggedPorts, IReadOnlyList<string> UntaggedPorts);
