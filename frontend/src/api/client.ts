import { BASE, deleteReq, downloadFile, fetchJson, parseJsonBody, postJson, putJson, qs, request, type QueryValue } from './http';
import type {
  PublicServiceSaveDto,
  PublishedServicesDto,
  SharedAddressDto,
  SharedAddressSaveDto,
  ServiceKey,
  ServiceNameSaveDto,
  ServiceVisitorDto,
  ActiveConnectionDto,
  ActiveGeoCountryDto,
  AlertNotificationDto,
  AlertRuleCreateDto,
  AlertRuleDto,
  AppSettingsDto,
  AppSettingsUpdateDto,
  AuditEntryDto,
  AddPasskeyDto,
  ApiKeyDto,
  AuthStatusDto,
  CreateApiKeyDto,
  CreatedApiKeyDto,
  CreateUserDto,
  PasskeyDto,
  PasskeyOptionsDto,
  PasskeySignInDto,
  SessionDto,
  SetupState,
  SetupStateDto,
  UpdateUserDto,
  UserDto,
  BrandingDto,
  ClassificationExplainDto,
  ClientActivityDto,
  ClientDto,
  ClientSessionDto,
  ClientTrafficSummaryDto,
  ClientUpdateDto,
  PresenceDto,
  PresenceStayDto,
  StayScope,
  ConfigChangeSet,
  DashboardDto,
  DashboardLayoutDto,
  DataPurgeResultDto,
  DeviceConfigHistory,
  DeviceCreateDto,
  DeviceDto,
  DeviceEvent,
  DeviceFirewall,
  DeviceHealth,
  DevicePorts,
  DeviceQueues,
  DeviceRouting,
  DeviceTls,
  DeviceVpn,
  DnsClientDomainDto,
  DnsDomainClientDto,
  DnsDomainCategoryDto,
  DnsDomainInfoDto,
  DnsQueryDto,
  DnsScope,
  DnsStatsDto,
  DnsTopClientDto,
  DnsTopDomainDto,
  FirmwareStatusDto,
  FleetIssues,
  GeoCountryDetailDto,
  GeoIpStatusDto,
  GeoTrafficCountryDto,
  HealthHistory,
  IdsFeedDto,
  IdsIncidentDetailDto,
  IdsIncidentDto,
  IdsIncidentFilter,
  IdsLiveFindingDto,
  IdsRuleDto,
  IdsRuleFileStatusDto,
  IdsSettingsDto,
  IdsSummaryDto,
  IdsSuppressionDto,
  IdsSuppressionSaveDto,
  Issue,
  LatencyHostDetailDto,
  MaintenanceSave,
  MaintenanceWindow,
  ModuleId,
  ModuleStateDto,
  MonitoredHostDto,
  MonitoringThresholds,
  NetworkReportDetailDto,
  NetworkReportSummaryDto,
  OidcConfigDto,
  OidcConfigUpdateDto,
  OidcFrontendConfigDto,
  Page,
  PortHistory,
  ProblemDetail,
  ProblemList,
  ProblemStatus,
  ProblemSummary,
  ReportSettingsDto,
  ReportSettingsUpdateDto,
  SettingsExportResultDto,
  SettingsImportResultDto,
  TestConnectionRequest,
  TestConnectionResult,
  TlsVerifyMode,
  TopTalkerTimelineDto,
  TopologyDto,
  TrafficByClientDto,
  TrafficDestinationDto,
  TrafficSearchResultDto,
  TrafficSummaryDto,
  TrafficTimePointDto,
  TrafficTimelineDto,
  UnifiClientDto,
  UnifiConfigCreateDto,
  UnifiConfigDto,
  UnifiConfigUpdateDto,
  UnifiDeviceDto,
  UnifiNetworkDto,
  UnifiSitesDto,
  UnifiSitesRequestDto,
  UnifiWifiBroadcastDto,
  UpdateStatusDto,
  WatchdogCheckPointDto,
  WatchdogEventDto,
  WatchdogOverviewDto,
  WatchdogTargetCreateDto,
  WatchdogTargetDto,
  WatchdogTargetUpdateDto,
} from './types';

function idsQuery(filter: IdsIncidentFilter, extra?: Record<string, QueryValue>): string {
  return qs({
    hours: filter.hours,
    severity: filter.severity,
    rule: filter.rule,
    client: filter.client,
    status: filter.status === 'all' ? undefined : filter.status,
    unacknowledged: filter.unacknowledged,
    search: filter.search,
    ...extra,
  });
}

export const api = {
  getDashboard: () => fetchJson<DashboardDto>('/dashboard'),
  getLogs: () => fetchJson<{ entries: { timestamp: string; time: string; topics: string; message: string }[]; connected: boolean }>('/logs'),
  getDevices: () => fetchJson<DeviceDto[]>('/devices'),
  getDevice: (id: string) => fetchJson<DeviceDto>(`/devices/${id}`),
  createDevice: (dto: DeviceCreateDto) => postJson<DeviceDto>('/devices', dto),
  updateDevice: (id: string, dto: Partial<DeviceCreateDto>) => putJson<DeviceDto>(`/devices/${id}`, dto),
  deleteDevice: (id: string) => deleteReq(`/devices/${id}`),
  getDeviceInterfaceLists: (id: string) => fetchJson<string[]>(`/devices/${id}/interface-lists`),
  probeInterfaceLists: (dto: { host: string; port: number; username: string; password: string; useTls?: boolean; tlsVerifyMode?: TlsVerifyMode; tlsCaCertificate?: string | null }) =>
    postJson<string[]>('/devices/probe-interface-lists', dto),
  testConnection: (dto: TestConnectionRequest) => postJson<TestConnectionResult>('/devices/test-connection', dto),
  getDeviceTls: (id: string) => fetchJson<DeviceTls>(`/devices/${id}/tls`),
  trustDeviceCertificate: (id: string, fingerprintSha256: string) =>
    request('POST', `/devices/${id}/tls/trust`, { fingerprintSha256 }).then(() => undefined),
  getFleetIssues: () => fetchJson<FleetIssues>('/issues'),
  getDeviceIssues: (id: string) => fetchJson<Issue[]>(`/devices/${id}/issues`),
  getDeviceEvents: (id: string, area?: string, limit = 20) => fetchJson<DeviceEvent[]>(`/devices/${id}/events${qs({ area, limit })}`),
  getDeviceHealth: (id: string) => fetchJson<DeviceHealth>(`/devices/${id}/health`),
  getDeviceHealthHistory: (id: string, hours: number) => fetchJson<HealthHistory>(`/devices/${id}/health/history${qs({ hours })}`),
  setIgnoredSensors: (id: string, sensorKeys: string[]) => request('PUT', `/devices/${id}/health/ignored`, { sensorKeys }).then(() => undefined),
  getDevicePorts: (id: string) => fetchJson<DevicePorts>(`/devices/${id}/ports`),
  getPortHistory: (id: string, port: string, hours: number) =>
    fetchJson<PortHistory>(`/devices/${id}/ports/${encodeURIComponent(port)}/history${qs({ hours })}`),
  getDeviceVpn: (id: string, pppPage: number, pppQ: string) => fetchJson<DeviceVpn>(`/devices/${id}/vpn${qs({ pppPage, pppSize: 25, pppQ })}`),
  getDeviceRouting: (id: string) => fetchJson<DeviceRouting>(`/devices/${id}/routing`),
  getDeviceQueues: (id: string) => fetchJson<DeviceQueues>(`/devices/${id}/queues`),
  getDeviceFirewall: (id: string, hours: number) => fetchJson<DeviceFirewall>(`/devices/${id}/firewall/filter${qs({ hours })}`),
  getMonitoringThresholds: () => fetchJson<MonitoringThresholds>('/settings/monitoring-thresholds'),
  updateMonitoringThresholds: (t: MonitoringThresholds) => putJson<MonitoringThresholds>('/settings/monitoring-thresholds', t),
  /** The next poll re-reads every device's configuration instead of using its poll cache (up to 5 min old). */
  refreshDeviceConfig: () => request('POST', '/devices/refresh-config').then(() => undefined),
  resetDeviceClients: (id: string) => request('POST', `/devices/${id}/reset-clients`).then(() => undefined),

  getLatencyHosts: () => fetchJson<MonitoredHostDto[]>('/latency/hosts'),
  getLatencyDetail: (id: string, hours?: number) =>
    fetchJson<LatencyHostDetailDto>(`/latency/hosts/${id}${qs({ hours })}`),
  createLatencyHost: (dto: { label?: string; host: string; sortOrder?: number }) =>
    postJson<MonitoredHostDto>('/latency/hosts', dto),
  deleteLatencyHost: (id: string) => deleteReq(`/latency/hosts/${id}`),

  getWatchdogOverview: (hours?: number, limit?: number) =>
    fetchJson<WatchdogOverviewDto>(`/watchdog${qs({ hours, limit })}`),
  getWatchdogTargets: () => fetchJson<WatchdogTargetDto[]>('/watchdog/targets'),
  getWatchdogEvents: (hours?: number, targetId?: string, limit?: number) =>
    fetchJson<WatchdogEventDto[]>(`/watchdog/events${qs({ hours, targetId, limit })}`),
  getWatchdogChecks: (id: string, hours?: number) =>
    fetchJson<WatchdogCheckPointDto[]>(`/watchdog/targets/${id}/checks${qs({ hours })}`),
  createWatchdogTarget: (dto: WatchdogTargetCreateDto) => postJson<WatchdogTargetDto>('/watchdog/targets', dto),
  updateWatchdogTarget: (id: string, dto: WatchdogTargetUpdateDto) =>
    putJson<WatchdogTargetDto>(`/watchdog/targets/${id}`, dto),
  deleteWatchdogTarget: (id: string) => deleteReq(`/watchdog/targets/${id}`),
  runWatchdogCheck: (id: string) => postJson<WatchdogTargetDto>(`/watchdog/targets/${id}/check`, {}),

  getIdsIncidents: (filter: IdsIncidentFilter, page = 1, pageSize = 50) =>
    fetchJson<Page<IdsIncidentDto>>(`/ids/incidents${idsQuery(filter, { page, pageSize })}`),
  getIdsIncident: (id: number) => fetchJson<IdsIncidentDetailDto>(`/ids/incidents/${id}`),
  acknowledgeIdsIncident: (id: number) => postJson<IdsIncidentDto>(`/ids/incidents/${id}/acknowledge`, {}),
  unacknowledgeIdsIncident: (id: number) => deleteReq(`/ids/incidents/${id}/acknowledge`),
  acknowledgeIdsIncidents: (filter: IdsIncidentFilter) =>
    postJson<{ count: number; acknowledgedAt: string }>(`/ids/incidents/acknowledge${idsQuery(filter)}`, {}),
  /** Undoes a bulk acknowledgement, identified by the `acknowledgedAt` it returned. */
  unacknowledgeIdsIncidents: (acknowledgedAt: string) => deleteReq(`/ids/incidents/acknowledge${qs({ at: acknowledgedAt })}`),
  purgeIdsIncidents: async (resolvedOnly: boolean) =>
    parseJsonBody<number>(await request('DELETE', `/ids/incidents${qs({ resolvedOnly })}`)),
  getIdsSummary: (hours: number) => fetchJson<IdsSummaryDto>(`/ids/summary${qs({ hours })}`),
  getIdsLive: () => fetchJson<IdsLiveFindingDto[]>('/ids/live'),
  getIdsRules: () => fetchJson<IdsRuleDto[]>('/ids/rules'),
  getIdsRuleStatus: () => fetchJson<IdsRuleFileStatusDto>('/ids/rules/status'),
  reloadIdsRules: () => postJson<IdsRuleFileStatusDto>('/ids/rules/reload', {}),
  downloadEffectiveIdsRules: () => downloadFile(`${BASE}/ids/rules/effective`),
  getIdsSuppressions: () => fetchJson<IdsSuppressionDto[]>('/ids/suppressions'),
  createIdsSuppression: (dto: IdsSuppressionSaveDto) => postJson<IdsSuppressionDto>('/ids/suppressions', dto),
  updateIdsSuppression: (id: string, dto: IdsSuppressionSaveDto) => putJson<IdsSuppressionDto>(`/ids/suppressions/${id}`, dto),
  deleteIdsSuppression: (id: string) => deleteReq(`/ids/suppressions/${id}`),
  getPublishedServices: (hours: number) => fetchJson<PublishedServicesDto>(`/ids/services${qs({ hours })}`),
  getServiceVisitors: (key: ServiceKey, hours: number) => fetchJson<ServiceVisitorDto[]>(`/ids/services/visitors${qs({ ...key, hours })}`),
  setServiceName: (dto: ServiceNameSaveDto) => putJson<{ changed: boolean }>('/ids/services/name', dto),
  setPublicService: (dto: PublicServiceSaveDto) => putJson<{ changed: boolean }>('/ids/services/public', dto),
  getSharedAddresses: () => fetchJson<SharedAddressDto[]>('/shared-addresses'),
  createSharedAddress: (dto: SharedAddressSaveDto) => postJson<SharedAddressDto>('/shared-addresses', dto),
  updateSharedAddress: (id: string, dto: SharedAddressSaveDto) => putJson<SharedAddressDto>(`/shared-addresses/${id}`, dto),
  deleteSharedAddress: (id: string) => deleteReq(`/shared-addresses/${id}`),
  getIdsFeeds: () => fetchJson<IdsFeedDto[]>('/ids/feeds'),
  setIdsFeedEnabled: (id: string, enabled: boolean) => putJson<IdsFeedDto[]>(`/ids/feeds/${id}?enabled=${enabled}`, {}),
  refreshIdsFeeds: () => postJson<void>('/ids/feeds/refresh', {}),
  /** Empty string removes the key; the key itself is never sent back */
  setAbuseChAuthKey: (authKey: string) => putJson<IdsFeedDto[]>('/ids/feeds/abusech-key', { authKey }),
  getIdsSettings: () => fetchJson<IdsSettingsDto>('/ids/settings'),
  updateIdsSettings: (dto: IdsSettingsDto) => putJson<IdsSettingsDto>('/ids/settings', dto),

  getTrafficApplications: (hours?: number, deviceId?: string, externalOnly?: boolean) =>
    fetchJson<TrafficSummaryDto>(`/traffic/applications${qs({ hours, deviceId, externalOnly })}`),
  getTrafficAppClients: (appName: string, hours?: number, externalOnly?: boolean) =>
    fetchJson<TrafficByClientDto[]>(`/traffic/applications/clients/${encodeURIComponent(appName).replace(/%2F/gi, '/')}${qs({ hours, externalOnly })}`),
  getTrafficAppDestinations: (appName: string, hours?: number, externalOnly?: boolean) =>
    fetchJson<TrafficDestinationDto[]>(`/traffic/applications/destinations/${encodeURIComponent(appName).replace(/%2F/gi, '/')}${qs({ hours, externalOnly })}`),
  searchTraffic: (q: string, hours?: number, externalOnly?: boolean) =>
    fetchJson<TrafficSearchResultDto>(`/traffic/search${qs({ q, hours, externalOnly })}`),
  /** `window` (epoch ms, from the client timeline) overrides the rolling `hours` range. */
  getClientTraffic: (clientId: number, hours?: number, externalOnly?: boolean, window?: { from: number; to: number } | null) =>
    fetchJson<ClientTrafficSummaryDto>(`/traffic/clients/${clientId}/applications${qs({
      hours,
      externalOnly,
      from: window ? new Date(window.from).toISOString() : undefined,
      to: window ? new Date(window.to).toISOString() : undefined,
    })}`),
  getClientTrafficTimeSeries: (clientId: number, hours?: number) =>
    fetchJson<TrafficTimePointDto[]>(`/traffic/clients/${clientId}/timeseries${qs({ hours })}`),
  getClientActivity: (clientId: number, hours: number, slots: number, externalOnly?: boolean) =>
    fetchJson<ClientActivityDto>(`/traffic/clients/${clientId}/activity${qs({ hours, slots, externalOnly })}`),
  getGeoTraffic: (hours?: number) =>
    fetchJson<GeoTrafficCountryDto[]>(`/traffic/geo${qs({ hours })}`),
  getGeoCountryDetail: (countryCode: string, hours?: number) =>
    fetchJson<GeoCountryDetailDto>(`/traffic/geo/${encodeURIComponent(countryCode)}${qs({ hours })}`),
  getActiveGeoTraffic: () =>
    fetchJson<ActiveGeoCountryDto[]>('/traffic/geo/active'),
  classifyTraffic: (params: {
    protocol: string;
    port?: number | null;
    srcPort?: number | null;
    ip?: string | null;
    hostname?: string | null;
    cnameTarget?: string | null;
    asName?: string | null;
    asDomain?: string | null;
  }) => fetchJson<ClassificationExplainDto>(`/traffic/classify${qs(params)}`),

  /** `unlisted` is how many open flows of these clients are left out, because there are too many. */
  getActiveConnections: async (limit?: number, maxClosedSeconds?: number, activeOnly?: boolean, clients?: string[]) => {
    const res = await request('GET', `/connections/active${qs({ limit, maxClosedSeconds, activeOnly, client: clients })}`);
    return { connections: await parseJsonBody<ActiveConnectionDto[]>(res), unlisted: Number(res.headers.get('X-Unlisted-Connections') ?? 0) };
  },

  getTrafficTimeline: (hours?: number, topN?: number, deviceId?: string, externalOnly?: boolean) =>
    fetchJson<TrafficTimelineDto>(`/traffic/timeseries${qs({ hours, topN, deviceId, externalOnly })}`),
  getTopTalkersTimeline: (hours?: number, topN?: number, deviceId?: string, externalOnly?: boolean) =>
    fetchJson<TopTalkerTimelineDto>(`/traffic/timeseries/talkers${qs({ hours, topN, deviceId, externalOnly })}`),

  getClients: (search?: string, source?: string) =>
    fetchJson<ClientDto[]>(`/clients${qs({ search, source })}`),
  getClient: (id: number) => fetchJson<ClientDto>(`/clients/${id}`),
  updateClient: (id: number, dto: ClientUpdateDto) => putJson<ClientDto>(`/clients/${id}`, dto),
  getClientIcons: () => fetchJson<string[]>('/clients/icons'),
  getPresence: (hours: number) => fetchJson<PresenceDto>(`/presence?hours=${hours}`),
  getPresenceStays: (params: { scope: StayScope; hours: number; search?: string; page: number; pageSize: number }) =>
    fetchJson<Page<PresenceStayDto>>(`/presence/stays${qs(params)}`),
  setPresenceAwayMinutes: (awayAfterMinutes: number) => putJson<{ awayAfterMinutes: number }>('/presence/settings', { awayAfterMinutes }),
  getClientSessions: (id: number, limit?: number) =>
    fetchJson<ClientSessionDto[]>(`/clients/${id}/sessions${qs({ limit })}`),
  resetClients: () => deleteReq('/clients'),

  // === App Settings ===
  getBranding: () => fetchJson<BrandingDto>('/settings/branding'),
  /** Empty name restores the default */
  updateBranding: (instanceName: string) => putJson<BrandingDto>('/settings/branding', { instanceName }),
  getAppSettings: () => fetchJson<AppSettingsDto>('/settings'),
  getGeoIpStatus: () => fetchJson<GeoIpStatusDto>('/settings/geoip'),
  /** Empty token removes the saved one */
  setGeoIpToken: (token: string) => putJson<GeoIpStatusDto>('/settings/geoip', { token }),
  getUpdateStatus: () => fetchJson<UpdateStatusDto>('/settings/updates'),
  setUpdateChecks: (enabled: boolean) => putJson<UpdateStatusDto>('/settings/updates', { enabled }),
  checkForUpdates: () => postJson<UpdateStatusDto>('/settings/updates/check', {}),
  getSetupState: () => fetchJson<SetupStateDto>('/settings/setup'),
  setSetupState: (state: SetupState) => putJson<SetupStateDto>('/settings/setup', { state }),
  updateAppSettings: (dto: AppSettingsUpdateDto) => putJson<AppSettingsDto>('/settings', dto),
  purgeExpiredData: () => postJson<DataPurgeResultDto>('/settings/purge', {}),
  purgeAllData: () => postJson<DataPurgeResultDto>('/settings/purge/all', {}),
  clearIconCache: () => deleteReq('/icons/cache'),
  /** Devices with their passwords, sign-in, retention, alert rules and channels, encrypted with `password` */
  exportSettings: (password: string) => postJson<SettingsExportResultDto>('/settings/export', { password }),
  /** `backup` is the parsed file; the server checks its format. A file that turns sign-in off needs `allowSignInOff`. */
  importSettings: (password: string, backup: unknown, allowSignInOff = false, setupCode?: string) =>
    postJson<SettingsImportResultDto>('/settings/import', { password, backup, allowSignInOff, setupCode }),

  // === Modules ===
  getModules: () => fetchJson<ModuleStateDto[]>('/modules'),
  updateModules: (modules: Partial<Record<ModuleId, boolean>>) => putJson<ModuleStateDto[]>('/modules', { modules }),

  // === UniFi Integration ===
  /** null when no UniFi controller is configured (204). */
  getUnifiConfig: async (): Promise<UnifiConfigDto | null> => (await fetchJson<UnifiConfigDto | undefined>('/unifi/config')) ?? null,
  createUnifiConfig: (dto: UnifiConfigCreateDto) => postJson<UnifiConfigDto>('/unifi/config', dto),
  updateUnifiConfig: (dto: UnifiConfigUpdateDto) => putJson<UnifiConfigDto>('/unifi/config', dto),
  deleteUnifiConfig: () => deleteReq('/unifi/config'),
  // A POST, so that the key stays out of URLs (they end up in access logs)
  getUnifiSites: (req: UnifiSitesRequestDto) => postJson<UnifiSitesDto>('/unifi/sites', req),
  syncUnifi: () => postJson<{ devices: number; clients: number; networks: number; wifiBroadcasts: number }>('/unifi/sync', {}),
  getUnifiDevices: () => fetchJson<UnifiDeviceDto[]>('/unifi/devices'),
  getUnifiClients: () => fetchJson<UnifiClientDto[]>('/unifi/clients'),
  getUnifiNetworks: () => fetchJson<UnifiNetworkDto[]>('/unifi/networks'),
  getUnifiWifiBroadcasts: () => fetchJson<UnifiWifiBroadcastDto[]>('/unifi/wifi/broadcasts'),

  // === Auth ===
  getAuthStatus: () => fetchJson<AuthStatusDto>('/auth/status'),
  getOidcConfig: () => fetchJson<OidcFrontendConfigDto>('/auth/oidc-config'),
  getOidcAdminConfig: () => fetchJson<OidcConfigDto>('/auth/oidc-config/admin'),
  updateOidcConfig: (dto: OidcConfigUpdateDto) => putJson<OidcConfigDto>('/auth/oidc-config', dto),
  signIn: (username: string, password: string) => postJson<SessionDto>('/auth/login', { username, password }),
  signOut: () => postJson<void>('/auth/logout', undefined),
  passkeySignInOptions: () => postJson<PasskeyOptionsDto>('/auth/passkeys/options', undefined),
  passkeySignIn: (dto: PasskeySignInDto) => postJson<SessionDto>('/auth/passkeys/login', dto),
  changePassword: (currentPassword: string, newPassword: string) => putJson<void>('/auth/me/password', { currentPassword, newPassword }),
  getMyPasskeys: () => fetchJson<PasskeyDto[]>('/auth/me/passkeys'),
  passkeyRegisterOptions: (currentPassword: string) => postJson<PasskeyOptionsDto>('/auth/me/passkeys/options', { currentPassword }),
  addPasskey: (dto: AddPasskeyDto) => postJson<PasskeyDto>('/auth/me/passkeys', dto),
  deletePasskey: (id: string) => deleteReq(`/auth/me/passkeys/${encodeURIComponent(id)}`),
  getUsers: () => fetchJson<UserDto[]>('/users'),
  createUser: (dto: CreateUserDto) => postJson<UserDto>('/users', dto),
  updateUser: (id: string, dto: UpdateUserDto) => putJson<UserDto>(`/users/${encodeURIComponent(id)}`, dto),
  deleteUser: (id: string) => deleteReq(`/users/${encodeURIComponent(id)}`),
  getApiKeys: () => fetchJson<ApiKeyDto[]>('/api-keys'),
  createApiKey: (dto: CreateApiKeyDto) => postJson<CreatedApiKeyDto>('/api-keys', dto),
  deleteApiKey: (id: string) => deleteReq(`/api-keys/${encodeURIComponent(id)}`),

  // === Alerts ===
  getAlertRules: () => fetchJson<AlertRuleDto[]>('/alerts/rules'),
  createAlertRule: (dto: AlertRuleCreateDto) => postJson<AlertRuleDto>('/alerts/rules', dto),
  updateAlertRule: (id: string, dto: Partial<AlertRuleCreateDto> & { enabled?: boolean; clearThreshold?: boolean }) =>
    putJson<AlertRuleDto>(`/alerts/rules/${id}`, dto),
  deleteAlertRule: (id: string) => deleteReq(`/alerts/rules/${id}`),
  getAlertSettings: () => fetchJson<Record<string, string>>('/alerts/settings'),
  updateAlertSettings: (settings: Record<string, string>) => putJson<void>('/alerts/settings', settings),
  getAlertNotifications: (limit?: number) =>
    fetchJson<AlertNotificationDto[]>(`/alerts/notifications${qs({ limit })}`),
  testAlert: (channel: string) => postJson<{ message: string }>('/alerts/test', { channel }),

  // === Problems (served at /incidents, the path predates the rename) ===
  getProblems: (status: ProblemStatus, hours: number) => fetchJson<ProblemList>(`/incidents${qs({ status, hours })}`),
  getProblemSummary: () => fetchJson<ProblemSummary>('/incidents/summary'),
  getProblem: (id: number) => fetchJson<ProblemDetail>(`/incidents/${id}`),
  /** The problem an alert message links to, by the problem's key and the alert's Unix time */
  findProblem: (key: string, at: string | null) => fetchJson<{ id: number; resolved: boolean }>(`/incidents/lookup${qs({ key, at: at ?? undefined })}`),
  acknowledgeProblem: (id: number) => request('POST', `/incidents/${id}/acknowledge`).then(() => undefined),
  unacknowledgeProblem: (id: number) => deleteReq(`/incidents/${id}/acknowledge`),

  // === Configuration history ===
  getConfigChanges: (hours: number) => fetchJson<ConfigChangeSet[]>(`/config-changes${qs({ hours })}`),
  getDeviceConfig: (id: string) => fetchJson<DeviceConfigHistory>(`/devices/${id}/config`),
  checkDeviceConfig: (id: string) => postJson<{ changes: number }>(`/devices/${id}/config/check`, {}),

  // === Maintenance ===
  getMaintenance: () => fetchJson<MaintenanceWindow[]>('/maintenance'),
  createMaintenance: (dto: MaintenanceSave) => postJson<MaintenanceWindow>('/maintenance', dto),
  updateMaintenance: (id: string, dto: MaintenanceSave) => putJson<MaintenanceWindow>(`/maintenance/${id}`, dto),
  endMaintenance: (id: string) => postJson<MaintenanceWindow>(`/maintenance/${id}/end`, {}),
  deleteMaintenance: (id: string) => deleteReq(`/maintenance/${id}`),

  // === Audit ===
  getAuditLog: (page?: number, pageSize?: number) =>
    fetchJson<Page<AuditEntryDto>>(`/audit${qs({ page, pageSize })}`),

  // === Firmware ===
  getFirmwareStatus: () => fetchJson<FirmwareStatusDto>('/firmware'),

  // === Topology ===
  getTopology: () => fetchJson<TopologyDto>('/topology'),

  // === Export ===
  exportClientsCsv: () => `${BASE}/export/clients/csv`,
  exportClientsJson: () => `${BASE}/export/clients/json`,
  exportTrafficCsv: (hours?: number) => `${BASE}/export/traffic/csv${qs({ hours })}`,
  exportTrafficJson: (hours?: number) => `${BASE}/export/traffic/json${qs({ hours })}`,
  exportLatencyCsv: (hours?: number) => `${BASE}/export/latency/csv${qs({ hours })}`,
  exportAuditCsv: (days?: number) => `${BASE}/export/audit/csv${qs({ days })}`,

  // === Dashboard Layout ===
  getDashboardLayout: () => fetchJson<DashboardLayoutDto>('/dashboard/layout'),
  saveDashboardLayout: (layoutJson: string) => putJson<DashboardLayoutDto>('/dashboard/layout', { layoutJson }),
  resetDashboardLayout: () => deleteReq('/dashboard/layout'),

  // === DNS Analytics ===
  getDnsStats: (hours?: number, scope?: DnsScope) =>
    fetchJson<DnsStatsDto>(`/dns/stats${qs({ hours, scope })}`),
  getDnsTopDomains: (hours?: number, page?: number, pageSize?: number, search?: string, scope?: DnsScope) =>
    fetchJson<Page<DnsTopDomainDto>>(`/dns/top-domains${qs({ hours, page, pageSize, search, scope })}`),
  getDnsTopClients: (hours?: number, scope?: DnsScope) =>
    fetchJson<Page<DnsTopClientDto>>(`/dns/top-clients${qs({ hours, scope })}`),
  getDnsQueries: (params: { hours?: number; page?: number; pageSize?: number; client?: string; domain?: string; type?: string; scope?: DnsScope }) =>
    fetchJson<Page<DnsQueryDto>>(`/dns/queries${qs(params)}`),
  getDnsDomainClients: (domain: string, hours?: number) =>
    fetchJson<DnsDomainClientDto[]>(`/dns/domain-clients${qs({ domain, hours })}`),
  getDnsClientDomains: (client: string, hours?: number, scope?: DnsScope) =>
    fetchJson<DnsClientDomainDto[]>(`/dns/client-domains${qs({ client, hours, scope })}`),
  getDnsQueryTypes: (hours?: number) =>
    fetchJson<{ type: string; count: number }[]>(`/dns/query-types${qs({ hours })}`),
  getDnsCategories: (domains: string[]) =>
    postJson<Record<string, DnsDomainCategoryDto>>('/dns/categories', { domains }),
  getDnsDomainInfo: (domains: string[]) =>
    postJson<Record<string, DnsDomainInfoDto>>('/dns/domain-info', { domains }),
  getDnsClientNames: () =>
    fetchJson<Record<string, string>>('/dns/client-names'),

  // === Network Reports ===
  getReports: (deviceId?: string | null, limit?: number) =>
    fetchJson<NetworkReportSummaryDto[]>(`/reports${qs({ deviceId, limit })}`),
  getReport: (id: string) => fetchJson<NetworkReportDetailDto>(`/reports/${id}`),
  getLatestReport: (deviceId?: string | null) =>
    fetchJson<NetworkReportDetailDto>(`/reports/latest${qs({ deviceId })}`),
  generateReportNow: () => postJson<NetworkReportDetailDto>('/reports/generate', {}),
  deleteReport: (id: string) => deleteReq(`/reports/${id}`),
  getReportSettings: () => fetchJson<ReportSettingsDto>('/reports/settings'),
  updateReportSettings: (dto: ReportSettingsUpdateDto) => putJson<ReportSettingsDto>('/reports/settings', dto),
};
