using System.ComponentModel.DataAnnotations;
using System.ComponentModel.DataAnnotations.Schema;

namespace MikrotikNetwork.Api.Models;

public enum DeviceType
{
    RouterOsRouter,
    RouterOsSwitch,
    TpLinkSwitch,
    SwitchOsSwitch,
}

public static class DeviceTypeExtensions
{
    /// <summary>Returns the vendor/source label for a device type: "Mikrotik", "TP-Link", etc.</summary>
    public static string ToSourceLabel(this DeviceType deviceType) => deviceType switch
    {
        DeviceType.TpLinkSwitch => "TP-Link",
        _ => "Mikrotik",
    };

    /// <summary>Maps a UniFi API state string to a normalised display status.</summary>
    public static string MapUnifiState(string state) => state.ToUpperInvariant() switch
    {
        "ONLINE" => "Online",
        "OFFLINE" => "Offline",
        "UPDATING" => "Updating",
        "PENDING_ADOPTION" or "ADOPTING" => "Pending",
        _ => state,
    };
}

public enum DeviceStatus
{
    Online,
    Offline,
    Pending,
    Error,
    Updating
}

public class Device
{
    public Guid Id { get; set; }

    [Required, MaxLength(100)]
    public string Name { get; set; } = string.Empty;

    [Required, MaxLength(255)]
    public string Host { get; set; } = string.Empty;

    public int Port { get; set; } = 8728;

    [Required, MaxLength(100)]
    public string Username { get; set; } = string.Empty;

    [Required, MaxLength(2000)]
    public string EncryptedPassword { get; set; } = string.Empty;

    public DeviceType DeviceType { get; set; }

    public DeviceStatus Status { get; set; } = DeviceStatus.Pending;

    [MaxLength(100)]
    public string? Model { get; set; }

    [MaxLength(50)]
    public string? FirmwareVersion { get; set; }

    [MaxLength(17)]
    public string? MacAddress { get; set; }

    [MaxLength(50)]
    public string? SerialNumber { get; set; }

    // Comma-separated RouterOS interface list names to treat as LAN (e.g. "LAN,VLANs").
    // When null/empty the polling service falls back to auto-detection.
    [MaxLength(500)]
    public string? LanInterfaceList { get; set; }

    // Comma-separated RouterOS interface list name(s) for the WAN (e.g. "WAN").
    // Used to exclude WAN-side IPs from local-subnet detection.
    [MaxLength(500)]
    public string? WanInterfaceList { get; set; }

    // Per-device polling interval in seconds. The polling service checks this
    // value and only polls the device when enough time has elapsed.
    public int PollingIntervalSeconds { get; set; } = 5;

    public double? CpuUsage { get; set; }

    public long? MemoryUsed { get; set; }

    public long? MemoryTotal { get; set; }

    public long? UptimeSeconds { get; set; }

    public DateTime CreatedAt { get; set; } = DateTime.UtcNow;

    public DateTime? LastSeenAt { get; set; }

    public ICollection<DeviceMetric> Metrics { get; set; } = [];
    public ICollection<ArpEntry> ArpEntries { get; set; } = [];
}

public class DeviceMetric
{
    public long Id { get; set; }

    public Guid DeviceId { get; set; }
    public Device Device { get; set; } = null!;

    public DateTime Timestamp { get; set; } = DateTime.UtcNow;

    public double? CpuUsage { get; set; }

    public long? MemoryUsed { get; set; }

    public long? TxBytes { get; set; }

    public long? RxBytes { get; set; }

    public double? TxRate { get; set; }

    public double? RxRate { get; set; }
}

public class MonitoredHost
{
    public Guid Id { get; set; }

    [Required, MaxLength(200)]
    public string Label { get; set; } = string.Empty;

    [Required, MaxLength(253)]
    public string Host { get; set; } = string.Empty;

    public bool Enabled { get; set; } = true;

    public int SortOrder { get; set; }
}

public class LatencyMeasurement
{
    public long Id { get; set; }

    public Guid MonitoredHostId { get; set; }
    public MonitoredHost MonitoredHost { get; set; } = null!;

    public DateTime Timestamp { get; set; } = DateTime.UtcNow;

    public double? LatencyMs { get; set; }

    public bool IsTimeout { get; set; }
}

public class ArpEntry
{
    public long Id { get; set; }

    public Guid DeviceId { get; set; }
    public Device Device { get; set; } = null!;

    [Required, MaxLength(45)]
    public string IpAddress { get; set; } = string.Empty;

    [Required, MaxLength(17)]
    public string MacAddress { get; set; } = string.Empty;

    /// <summary>Comma-separated non-link-local IPv6 addresses from ND table (stable + privacy).</summary>
    public string? Ipv6Address { get; set; }

    /// <summary>Link-local IPv6 address (fe80::) from the ND table.</summary>
    [MaxLength(45)]
    public string? LinkLocalIpv6 { get; set; }

    [MaxLength(50)]
    public string? Interface { get; set; }

    [MaxLength(200)]
    public string? Hostname { get; set; }

    public bool IsComplete { get; set; } = true;

    public DateTime LastSeenAt { get; set; } = DateTime.UtcNow;
}

public class TrafficEntry
{
    public long Id { get; set; }

    public Guid DeviceId { get; set; }
    public Device Device { get; set; } = null!;

    public DateTime Timestamp { get; set; } = DateTime.UtcNow;

    [MaxLength(100)]
    public string Application { get; set; } = "Unknown";

    [MaxLength(10)]
    public string Protocol { get; set; } = "TCP";

    public int? Port { get; set; }

    public long TxBytes { get; set; }

    public long RxBytes { get; set; }

    [MaxLength(45)]
    public string? SourceIp { get; set; }

    [MaxLength(17)]
    public string? SourceMac { get; set; }

    [MaxLength(45)]
    public string? DestinationIp { get; set; }

    [MaxLength(255)]
    public string? DestinationDomain { get; set; }

    [MaxLength(200)]
    public string? DestinationAsn { get; set; }

    [MaxLength(2)]
    public string? DestinationCountry { get; set; }

    public bool IsRouterOriginated { get; set; }
}

public class GeoTrafficSummary
{
    public long Id { get; set; }

    public DateTime BucketTime { get; set; }

    [Required, MaxLength(2)]
    public string CountryCode { get; set; } = string.Empty;

    [MaxLength(100)]
    public string? CountryName { get; set; }

    public long TxBytes { get; set; }

    public long RxBytes { get; set; }

    public long ConnectionCount { get; set; }
}

public class WanInfo
{
    public Guid Id { get; set; }

    public Guid DeviceId { get; set; }
    public Device Device { get; set; } = null!;

    [MaxLength(45)]
    public string? IpAddress { get; set; }

    /// <summary>Global IPv6 address on the WAN interface.</summary>
    [MaxLength(45)]
    public string? Ipv6Address { get; set; }

    [MaxLength(45)]
    public string? Gateway { get; set; }

    /// <summary>Gateway of the active ::/0 route.</summary>
    [MaxLength(45)]
    public string? Ipv6Gateway { get; set; }

    [MaxLength(45)]
    public string? Dns1 { get; set; }

    [MaxLength(45)]
    public string? Dns2 { get; set; }

    [MaxLength(45)]
    public string? Dns3 { get; set; }

    [MaxLength(45)]
    public string? Dns4 { get; set; }

    [MaxLength(200)]
    public string? IspName { get; set; }

    [MaxLength(50)]
    public string? Interface { get; set; }

    /// <summary>Public IPv4 address (fetched externally when behind CGNAT).</summary>
    [MaxLength(45)]
    public string? PublicIpv4 { get; set; }

    /// <summary>Public IPv6 address (fetched externally).</summary>
    [MaxLength(45)]
    public string? PublicIpv6 { get; set; }

    public long? UptimeSeconds { get; set; }

    public DateTime UpdatedAt { get; set; } = DateTime.UtcNow;
}

// === DNS Query Log ===

public class DnsQuery
{
    public long Id { get; set; }
    public DateTime Timestamp { get; set; }

    [MaxLength(45)]
    public string ClientIp { get; set; } = string.Empty;

    [MaxLength(255)]
    public string Domain { get; set; } = string.Empty;

    [MaxLength(10)]
    public string QueryType { get; set; } = string.Empty;
}

// === Unified Client ===

public class Client
{
    public long Id { get; set; }

    [Required, MaxLength(17)]
    public string MacAddress { get; set; } = string.Empty;

    [MaxLength(45)]
    public string? IpAddress { get; set; }

    /// <summary>Comma-separated non-link-local IPv6 addresses (stable + privacy extensions).</summary>
    public string? Ipv6Address { get; set; }

    /// <summary>Link-local IPv6 address (fe80::) from the ND table — used to resolve DNS client identity.</summary>
    [MaxLength(45)]
    public string? LinkLocalIpv6 { get; set; }

    [MaxLength(200)]
    public string? Hostname { get; set; }

    [MaxLength(200)]
    public string? DisplayName { get; set; }

    /// <summary>Icon key from a predefined set (e.g. "laptop", "phone", "tablet", "desktop", "tv", "iot", "printer", "camera", "console", "speaker", "server", "unknown")</summary>
    [MaxLength(30)]
    public string Icon { get; set; } = "unknown";

    [MaxLength(200)]
    public string? MacVendor { get; set; }

    /// <summary>DHCP vendor class identifier (option 60) from the client's lease, e.g. "android-dhcp-14" or "MSFT 5.0".</summary>
    [MaxLength(100)]
    public string? DhcpVendorClass { get; set; }

    /// <summary>Source: "Mikrotik", "UniFi", or "Both"</summary>
    [MaxLength(20)]
    public string Source { get; set; } = "Mikrotik";

    [MaxLength(50)]
    public string? Interface { get; set; }

    /// <summary>true = wired, false = wireless, null = unknown</summary>
    public bool? IsWired { get; set; }

    /// <summary>WiFi standard: "wifi4", "wifi5", "wifi6", "wifi6e", "wifi7", or null for wired</summary>
    [MaxLength(20)]
    public string? WifiTechnology { get; set; }

    /// <summary>WiFi channel number, null for wired</summary>
    public int? WifiChannel { get; set; }

    /// <summary>Link speed in Mbps for wired or WiFi TX rate</summary>
    public int? LinkSpeedMbps { get; set; }

    public int? Rssi { get; set; }

    public int? Signal { get; set; }

    /// <summary>Whether the client is currently present in the ARP/ND table (i.e. actively connected to the network).</summary>
    public bool IsConnected { get; set; }

    /// <summary>Live TX rate in bytes/sec (updated each poll)</summary>
    public long TxRate { get; set; }

    /// <summary>Live RX rate in bytes/sec (updated each poll)</summary>
    public long RxRate { get; set; }

    /// <summary>Total TX bytes since first seen</summary>
    public long TxBytes { get; set; }

    /// <summary>Total RX bytes since first seen</summary>
    public long RxBytes { get; set; }

    /// <summary>Previous poll TX bytes for rate calculation</summary>
    public long PrevTxBytes { get; set; }

    /// <summary>Previous poll RX bytes for rate calculation</summary>
    public long PrevRxBytes { get; set; }

    public long? UptimeSeconds { get; set; }

    /// <summary>MAC address of the UniFi AP/device this client is connected to (from UplinkDeviceId resolution).</summary>
    [MaxLength(50)]
    public string? UplinkDeviceMac { get; set; }

    public DateTime FirstSeenAt { get; set; } = DateTime.UtcNow;

    public DateTime LastSeenAt { get; set; } = DateTime.UtcNow;
}

/// <summary>Tracks individual connect/disconnect sessions for a client.</summary>
public class ClientSession
{
    public long Id { get; set; }

    public long ClientId { get; set; }
    public Client Client { get; set; } = null!;

    public DateTime ConnectedAt { get; set; } = DateTime.UtcNow;

    public DateTime? DisconnectedAt { get; set; }

    /// <summary>Traffic transmitted during this session (bytes).</summary>
    public long TxBytes { get; set; }

    /// <summary>Traffic received during this session (bytes).</summary>
    public long RxBytes { get; set; }

    /// <summary>IP address at connection time.</summary>
    [MaxLength(45)]
    public string? IpAddress { get; set; }

    /// <summary>Interface or AP the client was connected to.</summary>
    [MaxLength(100)]
    public string? Interface { get; set; }

    /// <summary>Signal strength (dBm) at connection time, if wireless.</summary>
    public int? Signal { get; set; }

    /// <summary>WiFi channel at connection time.</summary>
    public int? WifiChannel { get; set; }

    /// <summary>Host-name of the machine behind the MAC during this session; tells apart machines sharing a docking station.</summary>
    [MaxLength(200)]
    public string? Hostname { get; set; }
}

// === UniFi Network Application Integration ===

public class UnifiConfig
{
    public Guid Id { get; set; }

    [Required, MaxLength(500)]
    public string ApiHost { get; set; } = string.Empty;

    [Required, MaxLength(500)]
    public string EncryptedApiKey { get; set; } = string.Empty;

    [MaxLength(100)]
    public string? SiteName { get; set; }

    public bool Enabled { get; set; } = true;

    /// <summary>When true, accepts self-signed SSL certificates from the UniFi controller.</summary>
    public bool TrustSelfSignedCert { get; set; }

    public int PollingIntervalSeconds { get; set; } = 60;

    [MaxLength(20)]
    public string ConnectionStatus { get; set; } = "Disconnected";

    public DateTime CreatedAt { get; set; } = DateTime.UtcNow;

    public DateTime? LastPolledAt { get; set; }
}

public class UnifiDevice
{
    public long Id { get; set; }

    public Guid UnifiConfigId { get; set; }
    public UnifiConfig UnifiConfig { get; set; } = null!;

    /// <summary>The UniFi-native device ID (used for UplinkDeviceId matching).</summary>
    [MaxLength(50)]
    public string? UnifiDeviceId { get; set; }

    [MaxLength(200)]
    public string? Name { get; set; }

    [Required, MaxLength(50)]
    public string Mac { get; set; } = string.Empty;

    [MaxLength(100)]
    public string? Model { get; set; }

    [MaxLength(50)]
    public string? FirmwareVersion { get; set; }

    [MaxLength(50)]
    public string Status { get; set; } = "Unknown";

    [MaxLength(45)]
    public string? Ip { get; set; }

    public long? UptimeSeconds { get; set; }

    [MaxLength(50)]
    public string? DeviceType { get; set; }

    public DateTime LastSeenAt { get; set; } = DateTime.UtcNow;
}

public class UnifiClient
{
    public long Id { get; set; }

    public Guid UnifiConfigId { get; set; }
    public UnifiConfig UnifiConfig { get; set; } = null!;

    [MaxLength(200)]
    public string? Hostname { get; set; }

    [MaxLength(45)]
    public string? Ip { get; set; }

    [Required, MaxLength(50)]
    public string Mac { get; set; } = string.Empty;

    public int? Rssi { get; set; }

    public int? Signal { get; set; }

    public long? UptimeSeconds { get; set; }

    public long? TxBytes { get; set; }

    public long? RxBytes { get; set; }

    public bool IsWired { get; set; }

    public DateTime LastSeenAt { get; set; } = DateTime.UtcNow;
}

public class UnifiNetwork
{
    public long Id { get; set; }

    public Guid UnifiConfigId { get; set; }
    public UnifiConfig UnifiConfig { get; set; } = null!;

    [Required, MaxLength(200)]
    public string Name { get; set; } = string.Empty;

    [MaxLength(100)]
    public string? Subnet { get; set; }

    public int? VlanId { get; set; }

    [MaxLength(50)]
    public string? Purpose { get; set; }

    public bool DhcpEnabled { get; set; }

    [MaxLength(100)]
    public string? DhcpRange { get; set; }

    public DateTime LastUpdatedAt { get; set; } = DateTime.UtcNow;
}

public class UnifiWifiBroadcast
{
    public long Id { get; set; }

    public Guid UnifiConfigId { get; set; }
    public UnifiConfig UnifiConfig { get; set; } = null!;

    [Required, MaxLength(100)]
    public string BroadcastId { get; set; } = string.Empty;

    [Required, MaxLength(200)]
    public string Name { get; set; } = string.Empty;

    public bool Enabled { get; set; }

    public bool HideName { get; set; }

    [MaxLength(50)]
    public string? SecurityType { get; set; }

    [MaxLength(50)]
    public string? WifiType { get; set; }

    /// <summary>Comma-separated list: "2.4,5,6"</summary>
    [MaxLength(20)]
    public string? BroadcastingFrequencies { get; set; }

    public bool ClientIsolationEnabled { get; set; }

    [MaxLength(50)]
    public string? BroadcastingDeviceFilterType { get; set; }

    public DateTime LastUpdatedAt { get; set; } = DateTime.UtcNow;
}

// === Application Settings (key-value) ===

public class AppSetting
{
    [Key, MaxLength(100)]
    public string Key { get; set; } = string.Empty;

    [MaxLength(500)]
    public string Value { get; set; } = string.Empty;
}

// === Alert System ===

public enum AlertChannel
{
    Email,
    Webhook,
    Telegram
}

public enum AlertEventType
{
    DeviceOffline,
    DeviceOnline,
    HighCpu,
    HighMemory,
    HighLatency,
    LatencyTimeout,
    NewClient,
    FirmwareAvailable,
    WatchdogDnsChanged,
    WatchdogLatencyChanged,
    WatchdogUnreachable,
    WatchdogRecovered,
    IdsIncident
}

public class AlertRule
{
    public Guid Id { get; set; }

    [Required, MaxLength(200)]
    public string Name { get; set; } = string.Empty;

    public AlertEventType EventType { get; set; }

    public AlertChannel Channel { get; set; }

    /// <summary>Threshold value (e.g. CPU %, latency ms; minimum IdsSeverity for IDS incidents). Null for non-threshold events.</summary>
    public double? Threshold { get; set; }

    /// <summary>Cooldown in minutes between repeated alerts of same type/target.</summary>
    public int CooldownMinutes { get; set; } = 5;

    public bool Enabled { get; set; } = true;

    public DateTime CreatedAt { get; set; } = DateTime.UtcNow;
}

public class AlertNotification
{
    public long Id { get; set; }

    public Guid? AlertRuleId { get; set; }
    public AlertRule? AlertRule { get; set; }

    public AlertEventType EventType { get; set; }

    public AlertChannel Channel { get; set; }

    [MaxLength(500)]
    public string Message { get; set; } = string.Empty;

    public bool Delivered { get; set; }

    [MaxLength(500)]
    public string? Error { get; set; }

    public DateTime CreatedAt { get; set; } = DateTime.UtcNow;
}

// === Watchdog (DNS / ping change tracking) ===

public enum WatchdogCheckType
{
    Dns,
    Ping
}

public enum WatchdogEventKind
{
    Baseline,
    DnsChanged,
    LatencyChanged,
    Unreachable,
    Recovered
}

public class WatchdogTarget
{
    public Guid Id { get; set; }

    [Required, MaxLength(200)]
    public string Label { get; set; } = string.Empty;

    [Required, MaxLength(253)]
    public string Hostname { get; set; } = string.Empty;

    public WatchdogCheckType CheckType { get; set; }

    /// <summary>DNS only: name server to query ("1.1.1.1", "1.1.1.1:5353", "[2606:4700::1111]:53"). Null uses the system resolver.</summary>
    [MaxLength(100)]
    public string? DnsServer { get; set; }

    public int CheckIntervalSeconds { get; set; } = 180;

    public bool Enabled { get; set; } = true;

    public int SortOrder { get; set; }

    /// <summary>Ping only: length of the window whose average latency is compared against the previous window.</summary>
    public int LatencyWindowMinutes { get; set; } = 15;

    /// <summary>Ping only: relative change (%) between two consecutive windows that raises a LatencyChanged event.</summary>
    public double LatencyChangePercent { get; set; } = 50;

    /// <summary>Last observed value, in the check type's canonical form (see WatchdogService).</summary>
    [MaxLength(2000)]
    public string? LastValue { get; set; }

    public double? LastLatencyMs { get; set; }

    public bool LastSuccess { get; set; } = true;

    [MaxLength(500)]
    public string? LastError { get; set; }

    public DateTime? LastCheckedAt { get; set; }

    public DateTime? LastChangedAt { get; set; }
}

/// <summary>A single check result. Kept for latency windows and the per-target sparkline.</summary>
public class WatchdogCheck
{
    public long Id { get; set; }

    public Guid WatchdogTargetId { get; set; }
    public WatchdogTarget WatchdogTarget { get; set; } = null!;

    public DateTime Timestamp { get; set; } = DateTime.UtcNow;

    public bool Success { get; set; }

    public double? LatencyMs { get; set; }

    [MaxLength(2000)]
    public string? Value { get; set; }

    [MaxLength(500)]
    public string? Error { get; set; }
}

/// <summary>A detected change — the entries rendered on the watchdog timeline.</summary>
public class WatchdogEvent
{
    public long Id { get; set; }

    public Guid WatchdogTargetId { get; set; }
    public WatchdogTarget WatchdogTarget { get; set; } = null!;

    public DateTime Timestamp { get; set; } = DateTime.UtcNow;

    public WatchdogCheckType CheckType { get; set; }

    public WatchdogEventKind Kind { get; set; }

    [MaxLength(2000)]
    public string? PreviousValue { get; set; }

    [MaxLength(2000)]
    public string? CurrentValue { get; set; }

    [MaxLength(500)]
    public string Message { get; set; } = string.Empty;
}

// === Audit Log ===

public class AuditLogEntry
{
    public long Id { get; set; }

    [MaxLength(100)]
    public string? Username { get; set; }

    [MaxLength(50)]
    public string Action { get; set; } = string.Empty;

    [MaxLength(100)]
    public string EntityType { get; set; } = string.Empty;

    [MaxLength(100)]
    public string? EntityId { get; set; }

    /// <summary>JSON details of the change.</summary>
    public string? Details { get; set; }

    [MaxLength(45)]
    public string? IpAddress { get; set; }

    public DateTime Timestamp { get; set; } = DateTime.UtcNow;
}

// === Firmware Tracking ===

public class FirmwareRelease
{
    public long Id { get; set; }

    [Required, MaxLength(50)]
    public string Channel { get; set; } = "stable";

    [Required, MaxLength(50)]
    public string Version { get; set; } = string.Empty;

    public DateTime? ReleaseDate { get; set; }

    [MaxLength(2000)]
    public string? ChangelogUrl { get; set; }

    public DateTime CheckedAt { get; set; } = DateTime.UtcNow;
}

// === Network Topology (LLDP/CDP neighbors) ===

public class TopologyLink
{
    public long Id { get; set; }

    public Guid DeviceId { get; set; }
    public Device Device { get; set; } = null!;

    [MaxLength(50)]
    public string LocalInterface { get; set; } = string.Empty;

    [MaxLength(200)]
    public string? RemoteIdentity { get; set; }

    [MaxLength(45)]
    public string? RemoteIp { get; set; }

    [MaxLength(50)]
    public string? RemoteInterface { get; set; }

    [MaxLength(50)]
    public string? RemotePlatform { get; set; }

    /// <summary>Matched device ID if the remote is a known device.</summary>
    public Guid? RemoteDeviceId { get; set; }

    public DateTime LastSeenAt { get; set; } = DateTime.UtcNow;
}

/// <summary>A MAC learned on a bridge port (RouterOS /interface/bridge/host); replaced on every poll.</summary>
public class BridgeHostEntry
{
    public long Id { get; set; }

    public Guid DeviceId { get; set; }
    public Device Device { get; set; } = null!;

    [Required, MaxLength(17)]
    public string MacAddress { get; set; } = string.Empty;

    /// <summary>Bridge port the MAC was learned on (a bond, not its member, for LACP links).</summary>
    [Required, MaxLength(50)]
    public string Interface { get; set; } = string.Empty;

    public int? VlanId { get; set; }

    public DateTime LastSeenAt { get; set; } = DateTime.UtcNow;
}

/// <summary>A VLAN configured on a device and the ports carrying it; replaced on every poll.</summary>
public class DeviceVlan
{
    public long Id { get; set; }

    public Guid DeviceId { get; set; }
    public Device Device { get; set; } = null!;

    public int VlanId { get; set; }

    /// <summary>Name of the VLAN interface for this ID, e.g. "vlan150-iot".</summary>
    [MaxLength(50)]
    public string? Name { get; set; }

    /// <summary>Comma-separated ports carrying the VLAN tagged.</summary>
    [MaxLength(1000)]
    public string TaggedPorts { get; set; } = string.Empty;

    /// <summary>Comma-separated ports carrying the VLAN untagged.</summary>
    [MaxLength(1000)]
    public string UntaggedPorts { get; set; } = string.Empty;
}

// === Dashboard Widget Layout ===

public class DashboardLayout
{
    public long Id { get; set; }

    /// <summary>Username or "default" for the default layout.</summary>
    [Required, MaxLength(200)]
    public string Username { get; set; } = "default";

    /// <summary>JSON-serialized widget layout configuration.</summary>
    public string LayoutJson { get; set; } = "[]";

    public DateTime UpdatedAt { get; set; } = DateTime.UtcNow;
}

// === Cloudflare Domain Intelligence ===

public class CloudflareConfig
{
    public Guid Id { get; set; }

    [Required, MaxLength(100)]
    public string AccountId { get; set; } = string.Empty;

    [Required, MaxLength(500)]
    public string EncryptedApiToken { get; set; } = string.Empty;

    public bool Enabled { get; set; } = true;

    public DateTime CreatedAt { get; set; } = DateTime.UtcNow;
}

public class DomainCategoryCache
{
    public long Id { get; set; }

    [Required, MaxLength(253)]
    public string Domain { get; set; } = string.Empty;

    /// <summary>JSON array of category objects from Cloudflare: [{id, name, super_category_id}]</summary>
    public string CategoriesJson { get; set; } = "[]";

    /// <summary>JSON array of Cloudflare security categories (risk_types): malware, phishing, C2… Same shape as CategoriesJson.</summary>
    public string RiskTypesJson { get; set; } = "[]";

    /// <summary>Application Cloudflare attributes the domain to, e.g. "Google".</summary>
    [MaxLength(100)]
    public string? Application { get; set; }

    public int? PopularityRank { get; set; }

    public double? RiskScore { get; set; }

    public DateTime FetchedAt { get; set; } = DateTime.UtcNow;

    /// <summary>Cache expires after this time. Re-fetch from API when expired.</summary>
    public DateTime ExpiresAt { get; set; } = DateTime.UtcNow.AddDays(7);
}

/// <summary>
/// Persistent favicon cache (survives pod restarts/redeploys, unlike the in-process
/// IMemoryCache layer in front of it). Keyed by the same "favicon:{domain}" key used
/// by IconsController.FetchFavicon. TTL is configurable via "retention.iconCache.days".
/// </summary>
public class IconCacheEntry
{
    public long Id { get; set; }

    [Required, MaxLength(300)]
    public string CacheKey { get; set; } = string.Empty;

    public byte[] Data { get; set; } = [];

    [MaxLength(100)]
    public string ContentType { get; set; } = "image/png";

    public DateTime FetchedAt { get; set; } = DateTime.UtcNow;

    public DateTime ExpiresAt { get; set; } = DateTime.UtcNow.AddDays(30);
}

// === Weekly Network Reports (FRITZ!Box-style periodic summary) ===

public class NetworkReport
{
    public Guid Id { get; set; }

    /// <summary>Null = network-wide summary report. Set = per-device report.</summary>
    public Guid? DeviceId { get; set; }
    public Device? Device { get; set; }

    public DateTime PeriodStart { get; set; }

    public DateTime PeriodEnd { get; set; }

    public DateTime GeneratedAt { get; set; } = DateTime.UtcNow;

    /// <summary>Serialized NetworkReportDataDto — kept as JSON so the report shape can evolve without migrations.</summary>
    public string DataJson { get; set; } = "{}";

    public bool Emailed { get; set; }

    /// <summary>
    /// Created by "Generate now" for an ad-hoc rolling window. The weekly schedule never chains
    /// from these, otherwise one manual run would shift every later period off midnight.
    /// </summary>
    public bool IsManual { get; set; }
}

// === Intrusion detection ===

public enum IdsSeverity
{
    Info = 1,
    Warning = 2,
    Critical = 3
}

/// <summary>
/// One continuous occurrence of a detection: opened the first time a rule fires for a key,
/// refreshed while it keeps firing, and resolved once it has been quiet for a while. The same
/// situation recurring later becomes a new incident, so the table reads as a timeline.
/// </summary>
public class IdsIncident
{
    public long Id { get; set; }

    /// <summary>Deduplication key, e.g. "scan|AA:BB:CC:DD:EE:FF|203.0.113.7".</summary>
    [Required, MaxLength(300)]
    public string Key { get; set; } = string.Empty;

    [Required, MaxLength(50)]
    public string RuleId { get; set; } = string.Empty;

    public IdsSeverity Severity { get; set; }

    [MaxLength(200)]
    public string Title { get; set; } = string.Empty;

    [MaxLength(1000)]
    public string Detail { get; set; } = string.Empty;

    public Guid? DeviceId { get; set; }

    /// <summary>MAC (upper case) when known, otherwise the IP — the same key the Connections page filters on.</summary>
    [MaxLength(45)]
    public string? ClientKey { get; set; }

    [MaxLength(45)]
    public string? ClientIp { get; set; }

    [MaxLength(17)]
    public string? ClientMac { get; set; }

    [MaxLength(45)]
    public string? PeerIp { get; set; }

    [MaxLength(255)]
    public string? PeerDomain { get; set; }

    public int? Port { get; set; }

    public int? SourcePort { get; set; }

    [MaxLength(10)]
    public string? Protocol { get; set; }

    /// <summary>True for port-forwarded flows from the internet; null when the source has no direction.</summary>
    public bool? Inbound { get; set; }

    public DateTime FirstSeenAt { get; set; }

    public DateTime LastSeenAt { get; set; }

    public DateTime? ResolvedAt { get; set; }

    /// <summary>Polls or events that reported this incident.</summary>
    public int HitCount { get; set; }

    /// <summary>Largest magnitude seen (ports scanned, failed logins, bytes uploaded…), rule-specific.</summary>
    public double? PeakMetric { get; set; }

    /// <summary>Serialized List&lt;IdsEvidenceDto&gt; captured at the peak (snapshot rules) or the latest events (event rules).</summary>
    public string? EvidenceJson { get; set; }

    public DateTime? AcknowledgedAt { get; set; }

    [MaxLength(100)]
    public string? AcknowledgedBy { get; set; }
}

/// <summary>
/// Mutes findings that match every set field; an empty list or null means any. A rule-only
/// suppression disables that rule.
/// </summary>
public class IdsSuppression
{
    public Guid Id { get; set; }

    [MaxLength(100)]
    public string? Name { get; set; }

    public bool Enabled { get; set; } = true;

    public List<string> RuleIds { get; set; } = [];

    /// <summary>Each matches the incident's client MAC or IP.</summary>
    public List<string> Clients { get; set; } = [];

    /// <summary>Matches the peer IP exactly or the peer domain and its subdomains.</summary>
    [MaxLength(255)]
    public string? Peer { get; set; }

    /// <summary>Destination ports, e.g. "22,80,6000-6100".</summary>
    [MaxLength(200)]
    public string? Ports { get; set; }

    /// <summary>Source ports in the same format; findings without a single source port still match.</summary>
    [MaxLength(200)]
    public string? SourcePorts { get; set; }

    [MaxLength(10)]
    public string? Protocol { get; set; }

    /// <summary>"inbound" or "outbound"; null for both.</summary>
    [MaxLength(10)]
    public string? Direction { get; set; }

    /// <summary>Findings above this severity still get through; null mutes every severity.</summary>
    public IdsSeverity? MaxSeverity { get; set; }

    [MaxLength(500)]
    public string? Reason { get; set; }

    [MaxLength(100)]
    public string? CreatedBy { get; set; }

    public DateTime CreatedAt { get; set; } = DateTime.UtcNow;

    public DateTime? ExpiresAt { get; set; }
}
