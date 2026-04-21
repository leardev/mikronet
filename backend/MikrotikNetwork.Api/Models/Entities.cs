using System.ComponentModel.DataAnnotations;
using System.ComponentModel.DataAnnotations.Schema;

namespace MikrotikNetwork.Api.Models;

public enum DeviceType
{
    RouterOsRouter,
    RouterOsSwitch,
    SwitchOsSwitch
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

    [Required, MaxLength(45)]
    public string Host { get; set; } = string.Empty;

    public int Port { get; set; } = 8728;

    [Required, MaxLength(100)]
    public string Username { get; set; } = string.Empty;

    [Required, MaxLength(500)]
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

    [MaxLength(45)]
    public string? DestinationIp { get; set; }

    [MaxLength(2)]
    public string? DestinationCountry { get; set; }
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

    [MaxLength(45)]
    public string? Gateway { get; set; }

    [MaxLength(45)]
    public string? Dns1 { get; set; }

    [MaxLength(45)]
    public string? Dns2 { get; set; }

    [MaxLength(200)]
    public string? IspName { get; set; }

    [MaxLength(50)]
    public string? Interface { get; set; }

    public long? UptimeSeconds { get; set; }

    public DateTime UpdatedAt { get; set; } = DateTime.UtcNow;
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
