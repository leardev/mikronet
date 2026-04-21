namespace MikrotikNetwork.Api.Dtos;

// === Device DTOs ===

public record DeviceCreateDto(
    string Name,
    string Host,
    int Port,
    string Username,
    string Password,
    string DeviceType
);

public record DeviceUpdateDto(
    string? Name,
    string? Host,
    int? Port,
    string? Username,
    string? Password
);

public record DeviceDto(
    Guid Id,
    string Name,
    string Host,
    int Port,
    string Username,
    string DeviceType,
    string Status,
    string? Model,
    string? FirmwareVersion,
    string? MacAddress,
    string? SerialNumber,
    double? CpuUsage,
    long? MemoryUsed,
    long? MemoryTotal,
    long? UptimeSeconds,
    DateTime CreatedAt,
    DateTime? LastSeenAt,
    string Source = "Mikrotik"
);

// === Dashboard DTOs ===

public record DashboardDto(
    int TotalDevices,
    int OnlineDevices,
    int TotalClients,
    double TotalThroughputTx,
    double TotalThroughputRx,
    int AlertCount,
    WanInfoDto? WanInfo,
    IReadOnlyList<DeviceDto> Devices
);

public record WanInfoDto(
    string? IpAddress,
    string? Gateway,
    string? Dns1,
    string? Dns2,
    string? IspName,
    string? Interface,
    long? UptimeSeconds
);

// === Latency DTOs ===

public record MonitoredHostDto(
    Guid Id,
    string Label,
    string Host,
    bool Enabled,
    int SortOrder,
    double? LatestLatencyMs
);

public record LatencyDataPointDto(
    DateTime Timestamp,
    double? LatencyMs,
    bool IsTimeout
);

public record LatencyHostDetailDto(
    MonitoredHostDto Host,
    IReadOnlyList<LatencyDataPointDto> Measurements
);

// === Traffic DTOs ===

public record TrafficByApplicationDto(
    string Application,
    long TxBytes,
    long RxBytes,
    long TotalBytes,
    double Percentage
);

public record TrafficSummaryDto(
    long TotalTxBytes,
    long TotalRxBytes,
    IReadOnlyList<TrafficByApplicationDto> Applications
);

// === Geo Traffic DTOs ===

public record GeoTrafficCountryDto(
    string CountryCode,
    string? CountryName,
    long TxBytes,
    long RxBytes,
    long ConnectionCount
);

// === ARP / Clients DTOs ===

public record ArpEntryDto(
    long Id,
    Guid DeviceId,
    string DeviceName,
    string IpAddress,
    string MacAddress,
    string? Interface,
    string? Hostname,
    bool IsComplete,
    DateTime LastSeenAt
);

// === Monitored Host Create ===

public record MonitoredHostCreateDto(
    string Label,
    string Host,
    int SortOrder
);

// === UniFi Integration DTOs ===

public record UnifiConfigDto(
    Guid Id,
    string ApiHost,
    string? SiteName,
    bool Enabled,
    int PollingIntervalSeconds,
    string ConnectionStatus,
    DateTime CreatedAt,
    DateTime? LastPolledAt
);

public record UnifiConfigCreateDto(
    string ApiHost,
    string ApiKey,
    string? SiteName,
    int PollingIntervalSeconds = 60
);

public record UnifiConfigUpdateDto(
    string? ApiHost,
    string? ApiKey,
    string? SiteName,
    bool? Enabled,
    int? PollingIntervalSeconds
);

public record UnifiSiteDto(
    string Id,
    string Name
);

public record UnifiDeviceDto(
    string Id,
    string? Name,
    string? MacAddress,
    string? Model,
    string? FirmwareVersion,
    string State,
    string? IpAddress,
    long? UptimeSeconds,
    string? DeviceType,
    DateTime LastSeenAt
);

public record UnifiClientDto(
    string Id,
    string? Name,
    string? IpAddress,
    string? MacAddress,
    string? Type,
    string? ConnectedAt,
    DateTime LastSeenAt
);

public record UnifiNetworkDto(
    string Id,
    string Name,
    string? Management,
    int? VlanId,
    bool Enabled,
    bool IsDefault,
    DateTime LastUpdatedAt
);
