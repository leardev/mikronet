namespace MikrotikNetwork.Api.Dtos;

// === App Settings DTOs ===

/// <summary>Display name of this installation.</summary>
public record BrandingDto(string? InstanceName);

public record AppSettingsDto(
    bool DnsEnrichment,
    int RetentionDeviceMetricsDays,
    int RetentionLatencyDays,
    int RetentionTrafficDays,
    int RetentionGeoTrafficDays,
    int RetentionArpEntriesDays,
    int RetentionClientSessionsDays,
    int RetentionDnsQueriesDays,
    int RetentionLogsDays,
    int RetentionIconCacheDays,
    int RetentionIdsDays = 90
);

public record AppSettingsUpdateDto(
    bool? DnsEnrichment,
    int? RetentionDeviceMetricsDays,
    int? RetentionLatencyDays,
    int? RetentionTrafficDays,
    int? RetentionGeoTrafficDays,
    int? RetentionArpEntriesDays,
    int? RetentionClientSessionsDays,
    int? RetentionDnsQueriesDays,
    int? RetentionLogsDays,
    int? RetentionIconCacheDays,
    int? RetentionIdsDays = null
);

// === Modules ===

public record ModuleStateDto(string Id, bool Enabled);

/// <summary>Module id → enabled; modules left out keep their current state.</summary>
public record ModulesUpdateDto(Dictionary<string, bool> Modules);

public record DataPurgeResultDto(
    int DeviceMetricsDeleted,
    int LatencyDeleted,
    int TrafficDeleted,
    int GeoTrafficDeleted,
    int ArpEntriesDeleted,
    int ClientSessionsDeleted,
    int DnsQueriesDeleted,
    int IdsIncidentsDeleted = 0
);

// === Network Reports (weekly FRITZ!Box-style summary) ===

public record DailyVolumeDto(DateOnly Date, long TxBytes, long RxBytes);

public record OutageEventDto(DateTime StartedAt, DateTime EndedAt, double DurationMinutes);

public record TopAppDto(string Application, long TxBytes, long RxBytes);

public record TopClientDto(string? MacAddress, string? DisplayName, string? IpAddress, long TxBytes, long RxBytes);

public record NewDeviceDto(string MacAddress, string? DisplayName, string? IpAddress, DateTime FirstSeenAt);

public record NetworkReportDataDto(
    List<DailyVolumeDto> DailyVolume,
    long TotalTxBytes,
    long TotalRxBytes,
    double? UptimePercent,
    int OutageCount,
    double OutageMinutesTotal,
    List<OutageEventDto> Outages,
    List<TopAppDto> TopApplications,
    List<TopClientDto> TopClients,
    List<NewDeviceDto> NewDevices,
    double? AvgCpuUsage,
    double? PeakCpuUsage,
    double? AvgMemoryUsedPercent
);

public record NetworkReportSummaryDto(
    Guid Id,
    Guid? DeviceId,
    string? DeviceName,
    DateTime PeriodStart,
    DateTime PeriodEnd,
    DateTime GeneratedAt,
    bool Emailed,
    long TotalTxBytes,
    long TotalRxBytes,
    double? UptimePercent,
    // Created by "Generate now" (a rolling 7-day window) rather than the weekly schedule
    bool IsManual
);

public record NetworkReportDetailDto(
    Guid Id,
    Guid? DeviceId,
    string? DeviceName,
    DateTime PeriodStart,
    DateTime PeriodEnd,
    DateTime GeneratedAt,
    bool Emailed,
    NetworkReportDataDto Data
);

public record ReportSettingsDto(bool Enabled, string? EmailTo);

public record ReportSettingsUpdateDto(bool? Enabled, string? EmailTo);


// === Device DTOs ===

public record DeviceCreateDto(
    string Name,
    string Host,
    int Port,
    string Username,
    string Password,
    string DeviceType,
    int? PollingIntervalSeconds = null
);

public record DeviceUpdateDto(
    string? Name,
    string? Host,
    int? Port,
    string? Username,
    string? Password,
    string? LanInterfaceList,
    string? WanInterfaceList,
    int? PollingIntervalSeconds = null
);

/// <summary>Payload for probing RouterOS interface lists before a device is saved.</summary>
public record ProbeInterfaceListsDto(
    string Host,
    int Port,
    string Username,
    string Password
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
    string? LanInterfaceList,
    string? WanInterfaceList,
    int PollingIntervalSeconds = 5,
    string Source = "Mikrotik"
);

// === Dashboard DTOs ===

public record DashboardDto(
    int TotalDevices,
    int OnlineDevices,
    int TotalClients,
    long TotalThroughputTx,
    long TotalThroughputRx,
    int AlertCount,
    WanInfoDto? WanInfo,
    IReadOnlyList<DeviceDto> Devices,
    IReadOnlyList<DashboardLatencyDto> Latency
);

public record DashboardLatencyDto(
    Guid Id,
    string Label,
    string Host,
    double? LatencyMs
);

public record WanInfoDto(
    string? IpAddress,
    string? Gateway,
    string? Dns1,
    string? Dns2,
    string? Dns3,
    string? Dns4,
    string? IspName,
    string? Interface,
    long? UptimeSeconds,
    string? PublicIpv4,
    string? PublicIpv6,
    string? Ipv6Address,
    string? Ipv6Gateway
);

// === DNS DTOs ===

public record DnsStatsDto(
    long TotalQueries,
    int UniqueClients,
    int UniqueDomains,
    double QueriesPerMinute
);

public record DnsTopDomainDto(
    string Domain,
    long QueryCount,
    int ClientCount,
    DateTime LastSeen
);

public record DnsTopClientDto(
    string ClientIp,
    long QueryCount,
    int DomainCount,
    DateTime LastSeen,
    // Every address merged into this row (the device's IPv4, IPv6 and link-local), ClientIp first
    IReadOnlyList<string> Addresses
);

public record DnsQueryDto(
    long Id,
    DateTime Timestamp,
    string ClientIp,
    string Domain,
    string QueryType
);

public record DnsDomainClientDto(
    string ClientIp,
    long QueryCount,
    DateTime LastSeen
);

public record DnsClientDomainDto(
    string Domain,
    long QueryCount,
    string TopQueryType,
    DateTime LastSeen
);

public record DnsPagedResult<T>(
    IReadOnlyList<T> Items,
    long TotalCount,
    int Page,
    int PageSize
);

public record DnsDomainInfoDto(
    string CountryCode,
    string CountryName,
    string AsName,
    string AsDomain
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

// === Watchdog DTOs ===

public record WatchdogTargetDto(
    Guid Id,
    string Label,
    string Hostname,
    string CheckType,
    string? DnsServer,
    int CheckIntervalSeconds,
    bool Enabled,
    int SortOrder,
    int LatencyWindowMinutes,
    double LatencyChangePercent,
    string? LastValue,
    double? LastLatencyMs,
    bool LastSuccess,
    string? LastError,
    DateTime? LastCheckedAt,
    DateTime? LastChangedAt
);

public record WatchdogTargetCreateDto(
    string Label,
    string Hostname,
    string CheckType,
    int? CheckIntervalSeconds,
    int? SortOrder,
    int? LatencyWindowMinutes,
    double? LatencyChangePercent,
    string? DnsServer = null
);

public record WatchdogTargetUpdateDto(
    string? Label,
    string? Hostname,
    string? CheckType,
    int? CheckIntervalSeconds,
    int? SortOrder,
    int? LatencyWindowMinutes,
    double? LatencyChangePercent,
    bool? Enabled,
    string? DnsServer = null
);

public record WatchdogEventDto(
    long Id,
    Guid TargetId,
    string TargetLabel,
    string Hostname,
    string CheckType,
    string Kind,
    string? PreviousValue,
    string? CurrentValue,
    string Message,
    DateTime Timestamp
);

public record WatchdogCheckPointDto(
    DateTime Timestamp,
    bool Success,
    double? LatencyMs,
    string? Value,
    string? Error
);

public record WatchdogSummaryDto(
    int TotalTargets,
    int EnabledTargets,
    int FailingTargets,
    int ChangesInRange
);

public record WatchdogOverviewDto(
    WatchdogSummaryDto Summary,
    IReadOnlyList<WatchdogTargetDto> Targets,
    IReadOnlyList<WatchdogEventDto> Events
);

// === Traffic DTOs ===

public record TrafficByApplicationDto(
    string Application,
    long TxBytes,
    long RxBytes,
    long TotalBytes,
    double Percentage,
    IReadOnlyList<TrafficDestinationDto>? TopDestinations,
    IReadOnlyList<TrafficPortBreakdownDto>? PortBreakdown = null
);

public record TrafficPortBreakdownDto(
    int Port,
    long TxBytes,
    long RxBytes,
    long TotalBytes
);

public record TrafficDestinationDto(
    string? Domain,
    string? Ip,
    string? Asn,
    int? Port,
    string? Protocol,
    long TxBytes,
    long RxBytes,
    long TotalBytes,
    string? CountryCode = null
);

public record TrafficSummaryDto(
    long TotalTxBytes,
    long TotalRxBytes,
    IReadOnlyList<TrafficByApplicationDto> Applications
);

/// <summary>A classification rule that matched, with the evidence that made it match.</summary>
public record ClassificationCandidateDto(
    string App,
    int Score,
    string Source,
    IReadOnlyList<string> Evidence
);

/// <summary>Why a connection was classified the way it was — the winner plus all matching rules.</summary>
public record ClassificationExplainDto(
    string App,
    string Source,
    string Protocol,
    int? Port,
    int? SrcPort,
    string? Ip,
    string? Hostname,
    string? AsName,
    string? AsDomain,
    IReadOnlyList<ClassificationCandidateDto> Candidates
);

public record TrafficByClientDto(
    string SourceIp,
    string? Hostname,
    long TxBytes,
    long RxBytes
);

public record TrafficTimePointDto(
    DateTime Timestamp,
    long TxBytesPerSec,
    long RxBytesPerSec
);

public record ClientTrafficByAppDto(
    string Application,
    long TxBytes,
    long RxBytes,
    long TotalBytes,
    double Percentage,
    IReadOnlyList<TrafficDestinationDto>? TopDestinations
);

public record ClientTrafficSummaryDto(
    long TotalTxBytes,
    long TotalRxBytes,
    IReadOnlyList<ClientTrafficByAppDto> Applications,
    IReadOnlyList<TrafficDestinationDto> TopDestinations
);

/// <summary>One slot of a client's activity timeline: bytes per application, in total (not per second).</summary>
public record ClientActivitySlotDto(
    DateTime Start,
    IReadOnlyList<TrafficTimelineSeriesDto> Applications
);

/// <summary>
/// A client's traffic split into equal slots aligned to multiples of <c>SlotMs</c> since the Unix
/// epoch, newest slot (still filling) last. Only slots with traffic are listed.
/// </summary>
public record ClientActivityDto(
    long SlotMs,
    IReadOnlyList<ClientActivitySlotDto> Slots
);

// === Traffic Timeline DTOs ===

public record TrafficTimelinePointDto(
    DateTime Timestamp,
    IReadOnlyList<TrafficTimelineSeriesDto> Series
);

public record TrafficTimelineSeriesDto(
    string Name,
    long TxBytes,
    long RxBytes
);

public record TrafficTimelineDto(
    IReadOnlyList<TrafficTimelinePointDto> Points,
    IReadOnlyList<string> SeriesNames,
    long PeakBytesPerSec,
    DateTime? PeakTime
);

public record TopTalkerTimelineDto(
    IReadOnlyList<TrafficTimelinePointDto> Points,
    IReadOnlyList<TopTalkerInfoDto> Talkers,
    long PeakBytesPerSec,
    DateTime? PeakTime
);

public record TopTalkerInfoDto(
    string Ip,
    string? Hostname,
    string Icon,
    long TotalBytes
);

// === Geo Traffic DTOs ===

public record TrafficSearchAppDto(
    string Application,
    long TxBytes,
    long RxBytes,
    long TotalBytes,
    double Percentage,
    IReadOnlyList<TrafficDestinationDto> Destinations,
    IReadOnlyList<TrafficByClientDto> Clients
);

public record TrafficSearchResultDto(
    IReadOnlyList<TrafficSearchAppDto> Applications
);

// === Geo Traffic DTOs (continued) ===

public record GeoTrafficCountryDto(
    string CountryCode,
    string? CountryName,
    long TxBytes,
    long RxBytes,
    long ConnectionCount
);

public record GeoCountryApplicationDto(
    string Application,
    long TxBytes,
    long RxBytes,
    long TotalBytes,
    double Percentage
);

public record GeoCountryProtocolDto(
    string Protocol,
    int? Port,
    string Name,
    long TxBytes,
    long RxBytes,
    long TotalBytes
);

public record GeoCountryDetailDto(
    string CountryCode,
    string? CountryName,
    long TxBytes,
    long RxBytes,
    long ConnectionCount,
    IReadOnlyList<GeoCountryApplicationDto> TopApplications,
    IReadOnlyList<GeoCountryProtocolDto> TopProtocols,
    IReadOnlyList<TrafficDestinationDto> TopDestinations
);

// Active geo traffic (live connections)
public record ActiveGeoCountryDto(
    string CountryCode,
    string? CountryName,
    long ConnectionCount,
    long TxBytes,
    long RxBytes
);

/// <summary>
/// A live entry from the router connection table, aggregated per client/peer/port/protocol.
/// Byte counters are the connection lifetime totals; rates are derived from the last poll delta.
/// </summary>
public record ActiveConnectionDto(
    string Id,
    Guid DeviceId,
    string DeviceName,
    string Protocol,
    string ClientIp,
    string? ClientMac,
    string? ClientName,
    string? ClientIcon,
    long? ClientId,
    string PeerIp,
    int? Port,
    // Client-side (initiator) port; null when the aggregated flow spans several source ports
    int? SourcePort,
    string? Domain,
    string Application,
    string? AsName,
    string? AsDomain,
    string? CountryCode,
    string? CountryName,
    long TxBytes,
    long RxBytes,
    long TotalBytes,
    long TxRate,
    long RxRate,
    int ConnectionCount,
    string? TcpState,
    bool IsRouterOriginated,
    // Whether the connection transferred data during the last poll
    bool IsActive,
    // Seconds since the connection last transferred data; null if it never has
    double? IdleSeconds,
    // Whether the router still tracks the connection; false once it has been torn down
    bool IsOpen,
    // Seconds since the router dropped the connection; null while it is still open
    double? ClosedSeconds,
    // RouterOS conntrack countdown: seconds until the router discards the entry by itself.
    // Reset on every packet, so a low value on a long timeout means the flow is long dead.
    double? TimeoutSeconds,
    // Initiated from the internet through a port forward (DSTNAT); the client is the local server
    bool IsInbound = false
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

// === Unified Client DTOs ===

public record ClientDto(
    long Id,
    string MacAddress,
    string? IpAddress,
    string? Ipv6Address,
    string? Hostname,
    string? DisplayName,
    string Icon,
    string? MacVendor,
    string? DhcpVendorClass,
    bool IsRandomizedMac,
    string Source,
    string? Interface,
    bool? IsWired,
    string? WifiTechnology,
    int? WifiChannel,
    int? LinkSpeedMbps,
    int? Rssi,
    int? Signal,
    bool IsConnected,
    long TxRate,
    long RxRate,
    long TxBytes,
    long RxBytes,
    long? UptimeSeconds,
    DateTime FirstSeenAt,
    DateTime LastSeenAt
);

public record ClientUpdateDto(
    string? DisplayName,
    string? Icon
);

public record ClientSessionDto(
    long Id,
    long ClientId,
    DateTime ConnectedAt,
    DateTime? DisconnectedAt,
    long TxBytes,
    long RxBytes,
    string? IpAddress,
    string? Interface,
    int? Signal,
    int? WifiChannel,
    string? Hostname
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
    bool TrustSelfSignedCert,
    DateTime CreatedAt,
    DateTime? LastPolledAt
);

public record UnifiConfigCreateDto(
    string ApiHost,
    string ApiKey,
    string? SiteName,
    int PollingIntervalSeconds = 60,
    bool TrustSelfSignedCert = false
);

public record UnifiConfigUpdateDto(
    string? ApiHost,
    string? ApiKey,
    string? SiteName,
    bool? Enabled,
    int? PollingIntervalSeconds,
    bool? TrustSelfSignedCert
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

public record UnifiWifiBroadcastDto(
    string Id,
    string Name,
    bool Enabled,
    bool HideName,
    string? SecurityType,
    string? WifiType,
    string? BroadcastingFrequencies,
    bool ClientIsolationEnabled,
    string? BroadcastingDeviceFilterType,
    DateTime LastUpdatedAt
);

// === Intrusion detection ===

public record IdsEvidenceDto(
    DateTime Time,
    string? ClientIp,
    string? PeerIp,
    int? Port,
    string? Protocol,
    string? Domain,
    string? Application,
    long? TxBytes,
    long? RxBytes,
    int? Connections,
    string? State,
    string? Country,
    string? Note);

public record IdsIncidentDto(
    long Id,
    string RuleId,
    string RuleTitle,
    string Source,
    // "info", "warning" or "critical"
    string Severity,
    string Title,
    string Detail,
    Guid? DeviceId,
    string? ClientKey,
    string? ClientIp,
    string? ClientMac,
    string? ClientName,
    long? ClientId,
    string? PeerIp,
    string? PeerDomain,
    int? Port,
    string? Protocol,
    DateTime FirstSeenAt,
    DateTime LastSeenAt,
    DateTime? ResolvedAt,
    bool IsOpen,
    int HitCount,
    double? PeakMetric,
    DateTime? AcknowledgedAt,
    string? AcknowledgedBy);

public record IdsIncidentDetailDto(IdsIncidentDto Incident, List<IdsEvidenceDto> Evidence);

public record IdsIncidentPageDto(List<IdsIncidentDto> Items, int Total, int Page, int PageSize);

public record IdsCountDto(string Key, string Label, int Count);

public record IdsTimelineBucketDto(DateTime Time, int Info, int Warning, int Critical);

public record IdsSummaryDto(
    int OpenCritical,
    int OpenWarning,
    int OpenInfo,
    int Unacknowledged,
    int InRange,
    List<IdsCountDto> ByRule,
    List<IdsCountDto> ByClient,
    List<IdsTimelineBucketDto> Timeline);

public record IdsLiveFindingDto(
    string Key,
    string RuleId,
    string RuleTitle,
    List<string> Why,
    string Severity,
    string Title,
    string Detail,
    string? ClientKey,
    string? ClientIp,
    string? ClientName,
    string? PeerIp,
    string? PeerDomain,
    int? Port,
    List<string> FlowIds,
    long? IncidentId,
    // False for hints that are shown live but never recorded
    bool Persisted);

public record IdsRuleDto(string Id, string Title, string Source, string DefaultSeverity, string Description, bool Muted, bool Enabled, bool Customized);

public record IdsRuleFileStatusDto(string? Path, bool Exists, DateTime LoadedAt, DateTime? FileModifiedAt, string? Error, List<string> CustomizedRules);

public record IdsSuppressionDto(
    Guid Id,
    string? Name,
    bool Enabled,
    // Empty means any rule / any client
    List<string> RuleIds,
    List<string> Clients,
    string? Peer,
    // e.g. "22,80,6000-6100"
    string? Ports,
    string? SourcePorts,
    string? Protocol,
    // "inbound", "outbound" or null for both
    string? Direction,
    // Findings above this severity are not muted; null mutes every severity
    string? MaxSeverity,
    string? Reason,
    string? CreatedBy,
    DateTime CreatedAt,
    DateTime? ExpiresAt);

public record IdsSuppressionSaveDto(
    string? Name = null,
    bool Enabled = true,
    List<string>? RuleIds = null,
    List<string>? Clients = null,
    string? Peer = null,
    string? Ports = null,
    string? SourcePorts = null,
    string? Protocol = null,
    string? Direction = null,
    string? MaxSeverity = null,
    string? Reason = null,
    // Mute for this many hours; null mutes until removed
    int? DurationHours = null,
    // On update: leave the expiry as it is and ignore DurationHours
    bool KeepExpiry = false,
    // Also acknowledge matching incidents that are still open
    bool AcknowledgeOpen = true);

public record IdsFeedDto(
    string Id,
    string Name,
    string Description,
    string Kind,
    string Severity,
    string InfoUrl,
    bool Enabled,
    int Entries,
    DateTime? UpdatedAt,
    string? Error,
    bool RequiresAuthKey,
    bool HasAuthKey);

public record IdsSettingsDto(List<string> AddressListPatterns);

/// <summary>abuse.ch Auth-Key for URLhaus/ThreatFox; null or empty removes it. Never returned by the API.</summary>
public record AbuseChAuthKeyDto(string? AuthKey);
