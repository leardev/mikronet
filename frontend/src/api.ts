const BASE = '/api/v1';

/** Returns auth headers if a token is available */
function authHeaders(): Record<string, string> {
  // Check for OIDC token in localStorage (oidc-client-ts stores it)
  // Or check test token
  const testToken = localStorage.getItem('test_jwt_token');
  if (testToken) return { Authorization: `Bearer ${testToken}` };

  // Look for oidc-client-ts stored user
  for (let i = 0; i < localStorage.length; i++) {
    const key = localStorage.key(i);
    if (key && key.startsWith('oidc.user:')) {
      try {
        const data = JSON.parse(localStorage.getItem(key)!);
        if (data?.access_token) return { Authorization: `Bearer ${data.access_token}` };
      } catch { /* ignore */ }
    }
  }
  return {};
}

async function extractErrorMessage(res: Response): Promise<string> {
  try {
    const data = await res.clone().json();
    if (data && typeof data.error === 'string') return data.error;
    // RFC 7807 problem details
    if (data && typeof data.title === 'string') return typeof data.detail === 'string' ? `${data.title}: ${data.detail}` : data.title;
  } catch { /* body wasn't JSON */ }
  return `API error: ${res.status}`;
}

/** Non-2xx API response; `status` lets callers tell client errors (no point retrying) from outages. */
export class ApiError extends Error {
  readonly status: number;
  constructor(message: string, status: number) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
  }
}

const unauthorizedListeners = new Set<() => void>();

/** Subscribe to 401 responses from any API call (expired/invalid session). */
export function onUnauthorized(listener: () => void): () => void {
  unauthorizedListeners.add(listener);
  return () => { unauthorizedListeners.delete(listener); };
}

async function ensureOk(res: Response): Promise<void> {
  if (res.ok) return;
  if (res.status === 401) unauthorizedListeners.forEach(l => l());
  throw new ApiError(await extractErrorMessage(res), res.status);
}

/** Parses a JSON body, tolerating empty responses (e.g. 204 No Content). */
async function parseJsonBody<T>(res: Response): Promise<T> {
  const text = await res.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

async function fetchJson<T>(url: string): Promise<T> {
  const res = await fetch(`${BASE}${url}`, { headers: authHeaders() });
  await ensureOk(res);
  return parseJsonBody<T>(res);
}

async function postJson<T>(url: string, body: unknown): Promise<T> {
  const res = await fetch(`${BASE}${url}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', ...authHeaders() },
    body: JSON.stringify(body),
  });
  await ensureOk(res);
  return parseJsonBody<T>(res);
}

async function putJson<T>(url: string, body: unknown): Promise<T> {
  const res = await fetch(`${BASE}${url}`, {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json', ...authHeaders() },
    body: JSON.stringify(body),
  });
  await ensureOk(res);
  return parseJsonBody<T>(res);
}

async function deleteReq(url: string): Promise<void> {
  const res = await fetch(`${BASE}${url}`, { method: 'DELETE', headers: authHeaders() });
  await ensureOk(res);
}

/** Strips any directory component so a server-supplied name can't escape the download folder. */
function sanitizeFilename(name: string): string {
  return name.replace(/[\\/]/g, '_').replace(/^\.+/, '').trim();
}

function filenameFor(res: Response, url: string): string {
  const disposition = res.headers.get('Content-Disposition');
  const match = disposition?.match(/filename\*?=(?:UTF-8'')?"?([^";]+)"?/i);
  if (match) {
    const decoded = sanitizeFilename(decodeURIComponent(match[1]));
    if (decoded) return decoded;
  }
  // .../export/traffic/json?hours=168 -> traffic.json
  const [path] = url.split('?');
  const parts = path.split('/').filter(Boolean);
  const format = parts.pop() ?? 'txt';
  const subject = parts.pop() ?? 'export';
  return `${subject}.${format}`;
}

/**
 * Downloads a file from an authenticated endpoint. A plain `<a href download>` cannot carry the
 * bearer token, so behind an auth proxy those links come back 401.
 */
export async function downloadFile(url: string): Promise<void> {
  const res = await fetch(url, { headers: authHeaders() });
  await ensureOk(res);

  const blob = await res.blob();
  const objectUrl = URL.createObjectURL(blob);
  try {
    const a = document.createElement('a');
    a.href = objectUrl;
    a.download = filenameFor(res, url);
    document.body.appendChild(a);
    a.click();
    a.remove();
  } finally {
    URL.revokeObjectURL(objectUrl);
  }
}

// Types
export interface DeviceDto {
  id: string;
  name: string;
  host: string;
  port: number;
  username: string;
  deviceType: string;
  status: string;
  model: string | null;
  firmwareVersion: string | null;
  macAddress: string | null;
  serialNumber: string | null;
  cpuUsage: number | null;
  memoryUsed: number | null;
  memoryTotal: number | null;
  uptimeSeconds: number | null;
  createdAt: string;
  lastSeenAt: string | null;
  lanInterfaceList: string | null;
  wanInterfaceList: string | null;
  pollingIntervalSeconds: number;
  source: string;
}

export interface WanInfoDto {
  ipAddress: string | null;
  gateway: string | null;
  dns1: string | null;
  dns2: string | null;
  dns3: string | null;
  dns4: string | null;
  ispName: string | null;
  interface: string | null;
  uptimeSeconds: number | null;
  publicIpv4: string | null;
  publicIpv6: string | null;
  ipv6Address: string | null;
  ipv6Gateway: string | null;
}

export interface DashboardDto {
  totalDevices: number;
  onlineDevices: number;
  totalClients: number;
  totalThroughputTx: number;
  totalThroughputRx: number;
  alertCount: number;
  wanInfo: WanInfoDto | null;
  devices: DeviceDto[];
  latency: DashboardLatencyDto[];
}

export interface DashboardLatencyDto {
  id: string;
  label: string;
  host: string;
  latencyMs: number | null;
}

export interface MonitoredHostDto {
  id: string;
  label: string;
  host: string;
  enabled: boolean;
  sortOrder: number;
  latestLatencyMs: number | null;
}

export interface LatencyDataPointDto {
  timestamp: string;
  latencyMs: number | null;
  isTimeout: boolean;
}

export interface LatencyHostDetailDto {
  host: MonitoredHostDto;
  measurements: LatencyDataPointDto[];
}

export interface TrafficDestinationDto {
  domain: string | null;
  ip: string | null;
  asn: string | null;
  port: number | null;
  protocol: string | null;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  countryCode: string | null;
}

export interface TrafficPortBreakdownDto {
  port: number;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
}

export interface TrafficByApplicationDto {
  application: string;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  percentage: number;
  topDestinations: TrafficDestinationDto[] | null;
  portBreakdown: TrafficPortBreakdownDto[] | null;
}

export interface TrafficSummaryDto {
  totalTxBytes: number;
  totalRxBytes: number;
  applications: TrafficByApplicationDto[];
}

export interface TrafficByClientDto {
  sourceIp: string;
  hostname: string | null;
  txBytes: number;
  rxBytes: number;
}

export interface ClientTrafficByAppDto {
  application: string;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  percentage: number;
  topDestinations: TrafficDestinationDto[] | null;
}

export interface ClientTrafficSummaryDto {
  totalTxBytes: number;
  totalRxBytes: number;
  applications: ClientTrafficByAppDto[];
  topDestinations: TrafficDestinationDto[];
}

export interface GeoTrafficCountryDto {
  countryCode: string;
  countryName: string | null;
  txBytes: number;
  rxBytes: number;
  connectionCount: number;
}

export interface GeoCountryApplicationDto {
  application: string;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  percentage: number;
}

export interface GeoCountryProtocolDto {
  protocol: string;
  port: number | null;
  name: string;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
}

export interface GeoCountryDetailDto {
  countryCode: string;
  countryName: string | null;
  txBytes: number;
  rxBytes: number;
  connectionCount: number;
  topApplications: GeoCountryApplicationDto[];
  topProtocols: GeoCountryProtocolDto[];
  topDestinations: TrafficDestinationDto[];
}

export interface TrafficSearchAppDto {
  application: string;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  percentage: number;
  destinations: TrafficDestinationDto[];
  clients: TrafficByClientDto[];
}

export interface TrafficSearchResultDto {
  applications: TrafficSearchAppDto[];
}

export interface AppSettingsDto {
  dnsEnrichment: boolean;
  retentionDeviceMetricsDays: number;
  retentionLatencyDays: number;
  retentionTrafficDays: number;
  retentionGeoTrafficDays: number;
  retentionArpEntriesDays: number;
  retentionClientSessionsDays: number;
  retentionDnsQueriesDays: number;
  retentionLogsDays: number;
  retentionIconCacheDays: number;
  retentionIdsDays: number;
}

export type ModuleId =
  | 'clients' | 'traffic' | 'connections' | 'security' | 'map'
  | 'topology' | 'dns' | 'watchdog' | 'logs' | 'reports';

export interface ModuleStateDto {
  id: ModuleId;
  enabled: boolean;
}

export interface AppSettingsUpdateDto {
  dnsEnrichment?: boolean;
  retentionDeviceMetricsDays?: number;
  retentionLatencyDays?: number;
  retentionTrafficDays?: number;
  retentionGeoTrafficDays?: number;
  retentionArpEntriesDays?: number;
  retentionClientSessionsDays?: number;
  retentionDnsQueriesDays?: number;
  retentionLogsDays?: number;
  retentionIconCacheDays?: number;
  retentionIdsDays?: number;
}

export interface DataPurgeResultDto {
  deviceMetricsDeleted: number;
  latencyDeleted: number;
  trafficDeleted: number;
  geoTrafficDeleted: number;
  arpEntriesDeleted: number;
  clientSessionsDeleted: number;
  dnsQueriesDeleted: number;
  idsIncidentsDeleted: number;
}

export interface ActiveGeoCountryDto {
  countryCode: string;
  countryName: string | null;
  connectionCount: number;
  txBytes: number;
  rxBytes: number;
}

export interface ClassificationCandidateDto {
  app: string;
  score: number;
  source: string;
  evidence: string[];
}

export interface ClassificationExplainDto {
  app: string;
  source: string;
  protocol: string;
  port: number | null;
  srcPort: number | null;
  ip: string | null;
  hostname: string | null;
  asName: string | null;
  asDomain: string | null;
  candidates: ClassificationCandidateDto[];
}

export interface ActiveConnectionDto {
  id: string;
  deviceId: string;
  deviceName: string;
  protocol: string;
  clientIp: string;
  clientMac: string | null;
  clientName: string | null;
  clientIcon: string | null;
  clientId: number | null;
  peerIp: string;
  port: number | null;
  sourcePort: number | null;
  domain: string | null;
  application: string;
  asName: string | null;
  asDomain: string | null;
  countryCode: string | null;
  countryName: string | null;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  txRate: number;
  rxRate: number;
  connectionCount: number;
  tcpState: string | null;
  isRouterOriginated: boolean;
  isActive: boolean;
  idleSeconds: number | null;
  isOpen: boolean;
  closedSeconds: number | null;
  /** RouterOS conntrack countdown until the router discards the entry; reset on every packet. */
  timeoutSeconds: number | null;
  /** Initiated from the internet through a port forward; the client is the local server. */
  isInbound: boolean;
}

// === Intrusion detection ===

export type IdsSeverity = 'info' | 'warning' | 'critical';

export interface IdsEvidenceDto {
  time: string;
  clientIp: string | null;
  peerIp: string | null;
  port: number | null;
  protocol: string | null;
  domain: string | null;
  application: string | null;
  txBytes: number | null;
  rxBytes: number | null;
  connections: number | null;
  state: string | null;
  country: string | null;
  note: string | null;
}

export interface IdsIncidentDto {
  id: number;
  ruleId: string;
  ruleTitle: string;
  source: string;
  severity: IdsSeverity;
  title: string;
  detail: string;
  deviceId: string | null;
  clientKey: string | null;
  clientIp: string | null;
  clientMac: string | null;
  clientName: string | null;
  clientId: number | null;
  peerIp: string | null;
  peerDomain: string | null;
  port: number | null;
  protocol: string | null;
  firstSeenAt: string;
  lastSeenAt: string;
  resolvedAt: string | null;
  isOpen: boolean;
  hitCount: number;
  peakMetric: number | null;
  acknowledgedAt: string | null;
  acknowledgedBy: string | null;
}

export interface IdsIncidentDetailDto {
  incident: IdsIncidentDto;
  evidence: IdsEvidenceDto[];
}

export interface IdsIncidentPageDto {
  items: IdsIncidentDto[];
  total: number;
  page: number;
  pageSize: number;
}

export interface IdsCountDto {
  key: string;
  label: string;
  count: number;
}

export interface IdsTimelineBucketDto {
  time: string;
  info: number;
  warning: number;
  critical: number;
}

export interface IdsSummaryDto {
  openCritical: number;
  openWarning: number;
  openInfo: number;
  unacknowledged: number;
  inRange: number;
  byRule: IdsCountDto[];
  byClient: IdsCountDto[];
  timeline: IdsTimelineBucketDto[];
}

export interface IdsLiveFindingDto {
  key: string;
  ruleId: string;
  /** Catalog title of the rule, e.g. "Risky service over the internet". */
  ruleTitle: string;
  /** Why it fired: matched conditions with the flow's values, thresholds passed, severity changes. */
  why: string[];
  severity: IdsSeverity;
  title: string;
  detail: string;
  clientKey: string | null;
  clientIp: string | null;
  clientName: string | null;
  peerIp: string | null;
  peerDomain: string | null;
  port: number | null;
  flowIds: string[];
  incidentId: number | null;
  /** False for hints shown live but never recorded. */
  persisted: boolean;
}

export interface IdsRuleDto {
  id: string;
  title: string;
  source: string;
  defaultSeverity: IdsSeverity;
  description: string;
  muted: boolean;
  /** False when switched off in the rules file. */
  enabled: boolean;
  /** True when the override rules file changes this rule. */
  customized: boolean;
}

export interface IdsRuleFileStatusDto {
  /** Override file path (Ids:RulesFile); null when none is configured. */
  path: string | null;
  exists: boolean;
  loadedAt: string;
  fileModifiedAt: string | null;
  /** Why the override file was rejected; the previous rules stay active. */
  error: string | null;
  customizedRules: string[];
}

export type IdsMuteDirection = 'inbound' | 'outbound';

export interface IdsSuppressionDto {
  id: string;
  name: string | null;
  enabled: boolean;
  /** Empty means any rule. */
  ruleIds: string[];
  /** Client MACs or IPs; empty means any client. */
  clients: string[];
  /** IP, or hostname including its subdomains. */
  peer: string | null;
  /** Destination ports, e.g. "22,80,6000-6100". */
  ports: string | null;
  sourcePorts: string | null;
  protocol: string | null;
  /** Null for both directions. */
  direction: IdsMuteDirection | null;
  /** Findings above this severity are not muted; null mutes every severity. */
  maxSeverity: IdsSeverity | null;
  reason: string | null;
  createdBy: string | null;
  createdAt: string;
  expiresAt: string | null;
}

export interface IdsSuppressionSaveDto {
  name?: string | null;
  enabled?: boolean;
  ruleIds?: string[];
  clients?: string[];
  peer?: string | null;
  ports?: string | null;
  sourcePorts?: string | null;
  protocol?: string | null;
  direction?: IdsMuteDirection | null;
  maxSeverity?: IdsSeverity | null;
  reason?: string | null;
  /** Null mutes until removed. */
  durationHours?: number | null;
  /** On update: leave the expiry unchanged. */
  keepExpiry?: boolean;
  acknowledgeOpen?: boolean;
}

export interface IdsFeedDto {
  id: string;
  name: string;
  description: string;
  kind: 'Ip' | 'Domain';
  severity: IdsSeverity;
  infoUrl: string;
  enabled: boolean;
  entries: number;
  updatedAt: string | null;
  error: string | null;
  /** abuse.ch lists only download with a (free) Auth-Key */
  requiresAuthKey: boolean;
  hasAuthKey: boolean;
}

/** Display name of this installation (sidebar, browser tab, login screen) */
export interface BrandingDto {
  instanceName: string;
}

export interface IdsSettingsDto {
  addressListPatterns: string[];
}

export interface IdsIncidentFilter {
  hours?: number;
  severity?: IdsSeverity | null;
  rule?: string[];
  client?: string | null;
  status?: 'open' | 'resolved' | 'all';
  unacknowledged?: boolean;
  search?: string | null;
}

function idsQuery(filter: IdsIncidentFilter, extra?: Record<string, string>): string {
  const params = new URLSearchParams();
  if (filter.hours) params.set('hours', String(filter.hours));
  if (filter.severity) params.set('severity', filter.severity);
  if (filter.rule && filter.rule.length > 0) params.set('rule', filter.rule.join(','));
  if (filter.client) params.set('client', filter.client);
  if (filter.status && filter.status !== 'all') params.set('status', filter.status);
  if (filter.unacknowledged) params.set('unacknowledged', 'true');
  if (filter.search) params.set('search', filter.search);
  for (const [k, v] of Object.entries(extra ?? {})) params.set(k, v);
  const qs = params.toString();
  return qs ? `?${qs}` : '';
}

export interface ArpEntryDto {
  macAddress: string;
  interface: string | null;
  hostname: string | null;
  isComplete: boolean;
  lastSeenAt: string;
}

export interface ClientDto {
  id: number;
  macAddress: string;
  ipAddress: string | null;
  ipv6Address: string | null;
  hostname: string | null;
  displayName: string | null;
  icon: string;
  macVendor: string | null;
  /** DHCP vendor class (option 60) from the lease, e.g. "android-dhcp-14" or "MSFT 5.0". */
  dhcpVendorClass: string | null;
  /** Locally-administered MAC (e.g. a phone's private Wi-Fi address) — no vendor can be looked up. */
  isRandomizedMac: boolean;
  source: string;
  interface: string | null;
  isWired: boolean | null;
  wifiTechnology: string | null;
  wifiChannel: number | null;
  linkSpeedMbps: number | null;
  rssi: number | null;
  signal: number | null;
  isConnected: boolean;
  txRate: number;
  rxRate: number;
  txBytes: number;
  rxBytes: number;
  uptimeSeconds: number | null;
  firstSeenAt: string;
  lastSeenAt: string;
}

export interface ClientUpdateDto {
  displayName?: string;
  icon?: string;
}

export interface ClientSessionDto {
  id: number;
  clientId: number;
  connectedAt: string;
  disconnectedAt: string | null;
  txBytes: number;
  rxBytes: number;
  ipAddress: string | null;
  interface: string | null;
  signal: number | null;
  wifiChannel: number | null;
  /** Machine behind the MAC during this session — differs between sessions on a shared docking station */
  hostname: string | null;
}

export interface TrafficTimePointDto {
  timestamp: string;
  txBytesPerSec: number;
  rxBytesPerSec: number;
}

// === Traffic Timeline Types ===

export interface TrafficTimelineSeriesDto {
  name: string;
  txBytes: number;
  rxBytes: number;
}

export interface TrafficTimelinePointDto {
  timestamp: string;
  series: TrafficTimelineSeriesDto[];
}

/** One slot of a client's activity timeline: total bytes per application in that slot. */
export interface ClientActivitySlotDto {
  start: string;
  applications: TrafficTimelineSeriesDto[];
}

export interface ClientActivityDto {
  slotMs: number;
  slots: ClientActivitySlotDto[];
}

export interface TrafficTimelineDto {
  points: TrafficTimelinePointDto[];
  seriesNames: string[];
  peakBytesPerSec: number;
  peakTime: string | null;
}

export interface TopTalkerInfoDto {
  ip: string;
  hostname: string | null;
  icon: string;
  totalBytes: number;
}

export interface TopTalkerTimelineDto {
  points: TrafficTimelinePointDto[];
  talkers: TopTalkerInfoDto[];
  peakBytesPerSec: number;
  peakTime: string | null;
}

export interface DeviceCreateDto {
  name: string;
  host: string;
  port: number;
  username: string;
  password: string;
  deviceType: string;
  pollingIntervalSeconds?: number;
  lanInterfaceList?: string | null;
  wanInterfaceList?: string | null;
}

// === UniFi Integration Types ===

export interface UnifiConfigDto {
  id: string;
  apiHost: string;
  siteName: string | null;
  enabled: boolean;
  pollingIntervalSeconds: number;
  connectionStatus: string;
  trustSelfSignedCert: boolean;
  createdAt: string;
  lastPolledAt: string | null;
}

export interface UnifiConfigCreateDto {
  apiHost: string;
  apiKey: string;
  siteName?: string;
  pollingIntervalSeconds?: number;
}

export interface UnifiConfigUpdateDto {
  apiHost?: string;
  apiKey?: string;
  siteName?: string;
  enabled?: boolean;
  pollingIntervalSeconds?: number;
}

export interface UnifiSiteDto {
  id: string;
  name: string;
}

export interface UnifiDeviceDto {
  id: string;
  name: string | null;
  macAddress: string | null;
  model: string | null;
  firmwareVersion: string | null;
  state: string;
  ipAddress: string | null;
  uptimeSeconds: number | null;
  deviceType: string | null;
  lastSeenAt: string;
}

export interface UnifiClientDto {
  id: string;
  name: string | null;
  ipAddress: string | null;
  macAddress: string | null;
  type: string | null;
  connectedAt: string | null;
  lastSeenAt: string;
}

export interface UnifiNetworkDto {
  id: string;
  name: string;
  management: string | null;
  vlanId: number | null;
  enabled: boolean;
  isDefault: boolean;
  lastUpdatedAt: string;
}

export interface UnifiWifiBroadcastDto {
  id: string;
  name: string;
  enabled: boolean;
  hideName: boolean;
  securityType: string | null;
  wifiType: string | null;
  broadcastingFrequencies: string | null;
  clientIsolationEnabled: boolean;
  broadcastingDeviceFilterType: string | null;
  lastUpdatedAt: string;
}

// === Auth Types ===

export interface AuthStatusDto {
  authEnabled: boolean;
  authenticated: boolean;
  username: string | null;
  role: string;
  authority: string | null;
  clientId: string | null;
}

export interface OidcFrontendConfigDto {
  enabled: boolean;
  authority: string | null;
  clientId: string | null;
}

export interface OidcConfigDto {
  enabled: boolean;
  authority: string | null;
  clientId: string | null;
  adminGroups: string | null;
  viewerGroups: string | null;
  groupsClaim: string;
}

export interface OidcConfigUpdateDto {
  enabled?: boolean;
  authority?: string;
  clientId?: string;
  adminGroups?: string;
  viewerGroups?: string;
  groupsClaim?: string;
}

// === Network Reports ===

export interface DailyVolumeDto {
  date: string;
  txBytes: number;
  rxBytes: number;
}

export interface OutageEventDto {
  startedAt: string;
  endedAt: string;
  durationMinutes: number;
}

export interface TopAppDto {
  application: string;
  txBytes: number;
  rxBytes: number;
}

export interface TopClientDto {
  macAddress: string | null;
  displayName: string | null;
  ipAddress: string | null;
  txBytes: number;
  rxBytes: number;
}

export interface NewDeviceDto {
  macAddress: string;
  displayName: string | null;
  ipAddress: string | null;
  firstSeenAt: string;
}

export interface NetworkReportDataDto {
  dailyVolume: DailyVolumeDto[];
  totalTxBytes: number;
  totalRxBytes: number;
  uptimePercent: number | null;
  outageCount: number;
  outageMinutesTotal: number;
  outages: OutageEventDto[];
  topApplications: TopAppDto[];
  topClients: TopClientDto[];
  newDevices: NewDeviceDto[];
  avgCpuUsage: number | null;
  peakCpuUsage: number | null;
  avgMemoryUsedPercent: number | null;
}

export interface NetworkReportSummaryDto {
  id: string;
  deviceId: string | null;
  deviceName: string | null;
  periodStart: string;
  periodEnd: string;
  generatedAt: string;
  emailed: boolean;
  totalTxBytes: number;
  totalRxBytes: number;
  uptimePercent: number | null;
  /** Created by "Generate now" (rolling 7-day window) rather than the weekly schedule. */
  isManual: boolean;
}

export interface NetworkReportDetailDto {
  id: string;
  deviceId: string | null;
  deviceName: string | null;
  periodStart: string;
  periodEnd: string;
  generatedAt: string;
  emailed: boolean;
  data: NetworkReportDataDto;
}

export interface ReportSettingsDto {
  enabled: boolean;
  emailTo: string | null;
}

export interface ReportSettingsUpdateDto {
  enabled?: boolean;
  emailTo?: string;
}

// API functions
export const api = {
  getDashboard: () => fetchJson<DashboardDto>('/dashboard'),
  getLogs: () => fetchJson<{ entries: { timestamp: string; time: string; topics: string; message: string }[]; connected: boolean }>('/logs'),
  getDevices: () => fetchJson<DeviceDto[]>('/devices'),
  getDevice: (id: string) => fetchJson<DeviceDto>(`/devices/${id}`),
  createDevice: (dto: DeviceCreateDto) => postJson<DeviceDto>('/devices', dto),
  updateDevice: (id: string, dto: Partial<DeviceCreateDto>) => putJson<DeviceDto>(`/devices/${id}`, dto),
  deleteDevice: (id: string) => deleteReq(`/devices/${id}`),
  getDeviceInterfaceLists: (id: string) => fetchJson<string[]>(`/devices/${id}/interface-lists`),
  probeInterfaceLists: (dto: { host: string; port: number; username: string; password: string }) =>
    postJson<string[]>('/devices/probe-interface-lists', dto),
  /** The next poll re-reads every device's configuration instead of using its poll cache (up to 5 min old). */
  refreshDeviceConfig: () => fetch(`${BASE}/devices/refresh-config`, { method: 'POST', headers: authHeaders() }).then(ensureOk),
  resetDeviceClients: (id: string) => fetch(`${BASE}/devices/${id}/reset-clients`, { method: 'POST', headers: authHeaders() }).then(ensureOk),

  getLatencyHosts: () => fetchJson<MonitoredHostDto[]>('/latency/hosts'),
  getLatencyDetail: (id: string, hours?: number) =>
    fetchJson<LatencyHostDetailDto>(`/latency/hosts/${id}${hours ? `?hours=${hours}` : ''}`),
  createLatencyHost: (dto: { label: string; host: string; sortOrder: number }) =>
    postJson<MonitoredHostDto>('/latency/hosts', dto),
  deleteLatencyHost: (id: string) => deleteReq(`/latency/hosts/${id}`),

  getWatchdogOverview: (hours?: number, limit?: number) => {
    const params = new URLSearchParams();
    if (hours) params.set('hours', String(hours));
    if (limit) params.set('limit', String(limit));
    const qs = params.toString();
    return fetchJson<WatchdogOverviewDto>(`/watchdog${qs ? `?${qs}` : ''}`);
  },
  getWatchdogTargets: () => fetchJson<WatchdogTargetDto[]>('/watchdog/targets'),
  getWatchdogEvents: (hours?: number, targetId?: string, limit?: number) => {
    const params = new URLSearchParams();
    if (hours) params.set('hours', String(hours));
    if (targetId) params.set('targetId', targetId);
    if (limit) params.set('limit', String(limit));
    const qs = params.toString();
    return fetchJson<WatchdogEventDto[]>(`/watchdog/events${qs ? `?${qs}` : ''}`);
  },
  getWatchdogChecks: (id: string, hours?: number) =>
    fetchJson<WatchdogCheckPointDto[]>(`/watchdog/targets/${id}/checks${hours ? `?hours=${hours}` : ''}`),
  createWatchdogTarget: (dto: WatchdogTargetCreateDto) => postJson<WatchdogTargetDto>('/watchdog/targets', dto),
  updateWatchdogTarget: (id: string, dto: WatchdogTargetUpdateDto) =>
    putJson<WatchdogTargetDto>(`/watchdog/targets/${id}`, dto),
  deleteWatchdogTarget: (id: string) => deleteReq(`/watchdog/targets/${id}`),
  runWatchdogCheck: (id: string) => postJson<WatchdogTargetDto>(`/watchdog/targets/${id}/check`, {}),

  getIdsIncidents: (filter: IdsIncidentFilter, page = 1, pageSize = 50) =>
    fetchJson<IdsIncidentPageDto>(`/ids/incidents${idsQuery(filter, { page: String(page), pageSize: String(pageSize) })}`),
  getIdsIncident: (id: number) => fetchJson<IdsIncidentDetailDto>(`/ids/incidents/${id}`),
  acknowledgeIdsIncident: (id: number) => postJson<IdsIncidentDto>(`/ids/incidents/${id}/acknowledge`, {}),
  acknowledgeIdsIncidents: (filter: IdsIncidentFilter) => postJson<number>(`/ids/incidents/acknowledge${idsQuery(filter)}`, {}),
  purgeIdsIncidents: async (resolvedOnly: boolean) => {
    const res = await fetch(`${BASE}/ids/incidents?resolvedOnly=${resolvedOnly}`, { method: 'DELETE', headers: authHeaders() });
    await ensureOk(res);
    return parseJsonBody<number>(res);
  },
  getIdsSummary: (hours: number) => fetchJson<IdsSummaryDto>(`/ids/summary?hours=${hours}`),
  getIdsLive: () => fetchJson<IdsLiveFindingDto[]>('/ids/live'),
  getIdsRules: () => fetchJson<IdsRuleDto[]>('/ids/rules'),
  getIdsRuleStatus: () => fetchJson<IdsRuleFileStatusDto>('/ids/rules/status'),
  reloadIdsRules: () => postJson<IdsRuleFileStatusDto>('/ids/rules/reload', {}),
  downloadEffectiveIdsRules: () => downloadFile(`${BASE}/ids/rules/effective`),
  getIdsSuppressions: () => fetchJson<IdsSuppressionDto[]>('/ids/suppressions'),
  createIdsSuppression: (dto: IdsSuppressionSaveDto) => postJson<IdsSuppressionDto>('/ids/suppressions', dto),
  updateIdsSuppression: (id: string, dto: IdsSuppressionSaveDto) => putJson<IdsSuppressionDto>(`/ids/suppressions/${id}`, dto),
  deleteIdsSuppression: (id: string) => deleteReq(`/ids/suppressions/${id}`),
  getIdsFeeds: () => fetchJson<IdsFeedDto[]>('/ids/feeds'),
  setIdsFeedEnabled: (id: string, enabled: boolean) => putJson<IdsFeedDto[]>(`/ids/feeds/${id}?enabled=${enabled}`, {}),
  refreshIdsFeeds: () => postJson<void>('/ids/feeds/refresh', {}),
  /** Empty string removes the key; the key itself is never sent back */
  setAbuseChAuthKey: (authKey: string) => putJson<IdsFeedDto[]>('/ids/feeds/abusech-key', { authKey }),
  getIdsSettings: () => fetchJson<IdsSettingsDto>('/ids/settings'),
  updateIdsSettings: (dto: IdsSettingsDto) => putJson<IdsSettingsDto>('/ids/settings', dto),

  getTrafficApplications: (hours?: number, deviceId?: string, externalOnly?: boolean) => {
    const params = new URLSearchParams();
    if (hours) params.set('hours', String(hours));
    if (deviceId) params.set('deviceId', deviceId);
    if (externalOnly) params.set('externalOnly', 'true');
    const qs = params.toString();
    return fetchJson<TrafficSummaryDto>(`/traffic/applications${qs ? `?${qs}` : ''}`);
  },
  getTrafficAppClients: (appName: string, hours?: number, externalOnly?: boolean) => {
    const params = new URLSearchParams();
    if (hours) params.set('hours', String(hours));
    if (externalOnly) params.set('externalOnly', 'true');
    const qs = params.toString();
    return fetchJson<TrafficByClientDto[]>(`/traffic/applications/clients/${encodeURIComponent(appName).replace(/%2F/gi, '/')}${qs ? `?${qs}` : ''}`);
  },
  getTrafficAppDestinations: (appName: string, hours?: number, externalOnly?: boolean) => {
    const params = new URLSearchParams();
    if (hours) params.set('hours', String(hours));
    if (externalOnly) params.set('externalOnly', 'true');
    const qs = params.toString();
    return fetchJson<TrafficDestinationDto[]>(`/traffic/applications/destinations/${encodeURIComponent(appName).replace(/%2F/gi, '/')}${qs ? `?${qs}` : ''}`);
  },
  searchTraffic: (q: string, hours?: number, externalOnly?: boolean) => {
    const params = new URLSearchParams({ q });
    if (hours) params.set('hours', String(hours));
    if (externalOnly) params.set('externalOnly', 'true');
    return fetchJson<TrafficSearchResultDto>(`/traffic/search?${params.toString()}`);
  },
  /** `window` (epoch ms, from the client timeline) overrides the rolling `hours` range. */
  getClientTraffic: (clientId: number, hours?: number, externalOnly?: boolean, window?: { from: number; to: number } | null) => {
    const params = new URLSearchParams();
    if (hours) params.set('hours', String(hours));
    if (externalOnly) params.set('externalOnly', 'true');
    if (window) {
      params.set('from', new Date(window.from).toISOString());
      params.set('to', new Date(window.to).toISOString());
    }
    const qs = params.toString();
    return fetchJson<ClientTrafficSummaryDto>(`/traffic/clients/${clientId}/applications${qs ? `?${qs}` : ''}`);
  },
  getClientTrafficTimeSeries: (clientId: number, hours?: number) => {
    const params = new URLSearchParams();
    if (hours) params.set('hours', String(hours));
    const qs = params.toString();
    return fetchJson<TrafficTimePointDto[]>(`/traffic/clients/${clientId}/timeseries${qs ? `?${qs}` : ''}`);
  },
  getClientActivity: (clientId: number, hours: number, slots: number, externalOnly?: boolean) => {
    const params = new URLSearchParams({ hours: String(hours), slots: String(slots) });
    if (externalOnly) params.set('externalOnly', 'true');
    return fetchJson<ClientActivityDto>(`/traffic/clients/${clientId}/activity?${params.toString()}`);
  },
  getGeoTraffic: (hours?: number) =>
    fetchJson<GeoTrafficCountryDto[]>(`/traffic/geo${hours ? `?hours=${hours}` : ''}`),
  getGeoCountryDetail: (countryCode: string, hours?: number) =>
    fetchJson<GeoCountryDetailDto>(`/traffic/geo/${encodeURIComponent(countryCode)}${hours ? `?hours=${hours}` : ''}`),
  getActiveGeoTraffic: () =>
    fetchJson<ActiveGeoCountryDto[]>('/traffic/geo/active'),
  classifyTraffic: (params: {
    protocol: string;
    port?: number | null;
    srcPort?: number | null;
    ip?: string | null;
    hostname?: string | null;
    asName?: string | null;
    asDomain?: string | null;
  }) => {
    const qs = new URLSearchParams();
    qs.set('protocol', params.protocol);
    if (params.port != null) qs.set('port', String(params.port));
    if (params.srcPort != null) qs.set('srcPort', String(params.srcPort));
    if (params.ip) qs.set('ip', params.ip);
    if (params.hostname) qs.set('hostname', params.hostname);
    if (params.asName) qs.set('asName', params.asName);
    if (params.asDomain) qs.set('asDomain', params.asDomain);
    return fetchJson<ClassificationExplainDto>(`/traffic/classify?${qs.toString()}`);
  },

  getActiveConnections: (limit?: number, maxClosedSeconds?: number, activeOnly?: boolean, clients?: string[]) => {
    const params = new URLSearchParams();
    if (limit) params.set('limit', String(limit));
    if (maxClosedSeconds !== undefined) params.set('maxClosedSeconds', String(maxClosedSeconds));
    if (activeOnly) params.set('activeOnly', 'true');
    if (clients?.length) params.set('client', clients.join(','));
    const qs = params.toString();
    return fetchJson<ActiveConnectionDto[]>(`/connections/active${qs ? `?${qs}` : ''}`);
  },

  getTrafficTimeline: (hours?: number, topN?: number, deviceId?: string, externalOnly?: boolean) => {
    const params = new URLSearchParams();
    if (hours) params.set('hours', String(hours));
    if (topN) params.set('topN', String(topN));
    if (deviceId) params.set('deviceId', deviceId);
    if (externalOnly) params.set('externalOnly', 'true');
    const qs = params.toString();
    return fetchJson<TrafficTimelineDto>(`/traffic/timeseries${qs ? `?${qs}` : ''}`);
  },
  getTopTalkersTimeline: (hours?: number, topN?: number, deviceId?: string, externalOnly?: boolean) => {
    const params = new URLSearchParams();
    if (hours) params.set('hours', String(hours));
    if (topN) params.set('topN', String(topN));
    if (deviceId) params.set('deviceId', deviceId);
    if (externalOnly) params.set('externalOnly', 'true');
    const qs = params.toString();
    return fetchJson<TopTalkerTimelineDto>(`/traffic/timeseries/talkers${qs ? `?${qs}` : ''}`);
  },

  getClients: (search?: string, source?: string) => {
    const params = new URLSearchParams();
    if (search) params.set('search', search);
    if (source) params.set('source', source);
    const qs = params.toString();
    return fetchJson<ClientDto[]>(`/clients${qs ? `?${qs}` : ''}`);
  },
  getClient: (id: number) => fetchJson<ClientDto>(`/clients/${id}`),
  updateClient: (id: number, dto: ClientUpdateDto) => putJson<ClientDto>(`/clients/${id}`, dto),
  getClientIcons: () => fetchJson<string[]>('/clients/icons'),
  getClientSessions: (id: number, limit?: number) =>
    fetchJson<ClientSessionDto[]>(`/clients/${id}/sessions${limit ? `?limit=${limit}` : ''}`),
  resetClients: () => deleteReq('/clients'),

  // === App Settings ===
  getBranding: () => fetchJson<BrandingDto>('/settings/branding'),
  /** Empty name restores the default */
  updateBranding: (instanceName: string) => putJson<BrandingDto>('/settings/branding', { instanceName }),
  getAppSettings: () => fetchJson<AppSettingsDto>('/settings'),
  updateAppSettings: (dto: AppSettingsUpdateDto) => putJson<AppSettingsDto>('/settings', dto),
  purgeExpiredData: () => postJson<DataPurgeResultDto>('/settings/purge', {}),
  purgeAllData: () => postJson<DataPurgeResultDto>('/settings/purge/all', {}),
  clearIconCache: () => fetch(`${BASE}/icons/cache`, { method: 'DELETE', headers: authHeaders() }),

  // === Modules ===
  getModules: () => fetchJson<ModuleStateDto[]>('/modules'),
  updateModules: (modules: Partial<Record<ModuleId, boolean>>) => putJson<ModuleStateDto[]>('/modules', { modules }),

  // === UniFi Integration ===
  getUnifiConfig: async (): Promise<UnifiConfigDto | null> => {
    const res = await fetch(`${BASE}/unifi/config`, { headers: authHeaders() });
    if (res.status === 204) return null;
    await ensureOk(res);
    return res.json();
  },
  createUnifiConfig: (dto: UnifiConfigCreateDto) => postJson<UnifiConfigDto>('/unifi/config', dto),
  updateUnifiConfig: (dto: UnifiConfigUpdateDto) => putJson<UnifiConfigDto>('/unifi/config', dto),
  deleteUnifiConfig: () => deleteReq('/unifi/config'),
  getUnifiSites: (apiHost?: string, apiKey?: string) => {
    const params = new URLSearchParams();
    if (apiHost) params.set('apiHost', apiHost);
    if (apiKey) params.set('apiKey', apiKey);
    const qs = params.toString();
    return fetchJson<UnifiSiteDto[]>(`/unifi/sites${qs ? `?${qs}` : ''}`);
  },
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

  // === Alerts ===
  getAlertRules: () => fetchJson<AlertRuleDto[]>('/alerts/rules'),
  createAlertRule: (dto: AlertRuleCreateDto) => postJson<AlertRuleDto>('/alerts/rules', dto),
  updateAlertRule: (id: string, dto: Partial<AlertRuleCreateDto> & { enabled?: boolean; clearThreshold?: boolean }) =>
    putJson<AlertRuleDto>(`/alerts/rules/${id}`, dto),
  deleteAlertRule: (id: string) => deleteReq(`/alerts/rules/${id}`),
  getAlertSettings: () => fetchJson<Record<string, string>>('/alerts/settings'),
  updateAlertSettings: (settings: Record<string, string>) => putJson<void>('/alerts/settings', settings),
  getAlertNotifications: (limit?: number) =>
    fetchJson<AlertNotificationDto[]>(`/alerts/notifications${limit ? `?limit=${limit}` : ''}`),
  testAlert: (channel: string) => postJson<{ message: string }>('/alerts/test', { channel }),

  // === Audit ===
  getAuditLog: (page?: number, pageSize?: number) => {
    const params = new URLSearchParams();
    if (page) params.set('page', String(page));
    if (pageSize) params.set('pageSize', String(pageSize));
    const qs = params.toString();
    return fetchJson<AuditPageDto>(`/audit${qs ? `?${qs}` : ''}`);
  },

  // === Firmware ===
  getFirmwareStatus: () => fetchJson<FirmwareStatusDto>('/firmware'),

  // === Topology ===
  getTopology: () => fetchJson<TopologyDto>('/topology'),

  // === Export ===
  exportClientsCsv: () => `${BASE}/export/clients/csv`,
  exportClientsJson: () => `${BASE}/export/clients/json`,
  exportTrafficCsv: (hours?: number) => `${BASE}/export/traffic/csv${hours ? `?hours=${hours}` : ''}`,
  exportTrafficJson: (hours?: number) => `${BASE}/export/traffic/json${hours ? `?hours=${hours}` : ''}`,
  exportLatencyCsv: (hours?: number) => `${BASE}/export/latency/csv${hours ? `?hours=${hours}` : ''}`,
  exportAuditCsv: (days?: number) => `${BASE}/export/audit/csv${days ? `?days=${days}` : ''}`,

  // === Dashboard Layout ===
  getDashboardLayout: () => fetchJson<DashboardLayoutDto>('/dashboard/layout'),
  saveDashboardLayout: (layoutJson: string) => putJson<DashboardLayoutDto>('/dashboard/layout', { layoutJson }),
  resetDashboardLayout: () => deleteReq('/dashboard/layout'),

  // === Cloudflare Domain Intel ===
  getCloudflareConfig: () => fetchJson<CloudflareConfigDto>('/cloudflare/config'),
  upsertCloudflareConfig: (dto: CloudflareConfigUpsertDto) => putJson<CloudflareConfigDto>('/cloudflare/config', dto),
  deleteCloudflareConfig: () => deleteReq('/cloudflare/config'),
  testCloudflareConfig: (dto: CloudflareConfigUpsertDto) => postJson<{ success: boolean }>('/cloudflare/config/test', dto),
  getDomainCategories: (domains: string[]) => postJson<Record<string, DomainIntelResultDto>>('/cloudflare/domains', { domains }),
  getCloudflareCacheStats: () => fetchJson<{ total: number; expired: number; valid: number }>('/cloudflare/cache/stats'),
  clearCloudflareCache: () => deleteReq('/cloudflare/cache'),

  // === DNS Analytics ===
  getDnsStats: (hours?: number) =>
    fetchJson<DnsStatsDto>(`/dns/stats${hours ? `?hours=${hours}` : ''}`),
  getDnsTopDomains: (hours?: number, page?: number, pageSize?: number) => {
    const p = new URLSearchParams();
    if (hours) p.set('hours', String(hours));
    if (page) p.set('page', String(page));
    if (pageSize) p.set('pageSize', String(pageSize));
    return fetchJson<DnsPagedResult<DnsTopDomainDto>>(`/dns/top-domains?${p.toString()}`);
  },
  getDnsTopClients: (hours?: number) =>
    fetchJson<DnsPagedResult<DnsTopClientDto>>(`/dns/top-clients${hours ? `?hours=${hours}` : ''}`),
  getDnsQueries: (params: { hours?: number; page?: number; pageSize?: number; client?: string; domain?: string; type?: string }) => {
    const p = new URLSearchParams();
    if (params.hours) p.set('hours', String(params.hours));
    if (params.page) p.set('page', String(params.page));
    if (params.pageSize) p.set('pageSize', String(params.pageSize));
    if (params.client) p.set('client', params.client);
    if (params.domain) p.set('domain', params.domain);
    if (params.type) p.set('type', params.type);
    return fetchJson<DnsPagedResult<DnsQueryDto>>(`/dns/queries?${p.toString()}`);
  },
  getDnsDomainClients: (domain: string, hours?: number) =>
    fetchJson<DnsDomainClientDto[]>(`/dns/domain-clients?domain=${encodeURIComponent(domain)}${hours ? `&hours=${hours}` : ''}`),
  getDnsClientDomains: (client: string, hours?: number) =>
    fetchJson<DnsClientDomainDto[]>(`/dns/client-domains?client=${encodeURIComponent(client)}${hours ? `&hours=${hours}` : ''}`),
  getDnsQueryTypes: (hours?: number) =>
    fetchJson<{ type: string; count: number }[]>(`/dns/query-types${hours ? `?hours=${hours}` : ''}`),
  getDnsDomainInfo: (domain: string) =>
    fetchJson<DnsDomainInfoDto | null>(`/dns/domain-info?domain=${encodeURIComponent(domain)}`),
  getDnsClientNames: () =>
    fetchJson<Record<string, string>>('/dns/client-names'),

  // === Network Reports ===
  getReports: (deviceId?: string | null, limit?: number) => {
    const p = new URLSearchParams();
    if (deviceId) p.set('deviceId', deviceId);
    if (limit) p.set('limit', String(limit));
    const qs = p.toString();
    return fetchJson<NetworkReportSummaryDto[]>(`/reports${qs ? `?${qs}` : ''}`);
  },
  getReport: (id: string) => fetchJson<NetworkReportDetailDto>(`/reports/${id}`),
  getLatestReport: (deviceId?: string | null) =>
    fetchJson<NetworkReportDetailDto>(`/reports/latest${deviceId ? `?deviceId=${deviceId}` : ''}`),
  generateReportNow: () => postJson<NetworkReportDetailDto>('/reports/generate', {}),
  deleteReport: (id: string) => deleteReq(`/reports/${id}`),
  getReportSettings: () => fetchJson<ReportSettingsDto>('/reports/settings'),
  updateReportSettings: (dto: ReportSettingsUpdateDto) => putJson<ReportSettingsDto>('/reports/settings', dto),
};

// === New Types ===

// DNS Analytics
export interface DnsStatsDto {
  totalQueries: number;
  uniqueClients: number;
  uniqueDomains: number;
  queriesPerMinute: number;
}
export interface DnsTopDomainDto {
  domain: string;
  queryCount: number;
  clientCount: number;
  lastSeen: string;
}
export interface DnsTopClientDto {
  clientIp: string;
  queryCount: number;
  domainCount: number;
  lastSeen: string;
  /** Every address merged into this row (IPv4, IPv6, link-local), clientIp first. */
  addresses: string[];
}
export interface DnsQueryDto {
  id: number;
  timestamp: string;
  clientIp: string;
  domain: string;
  queryType: string;
}
export interface DnsDomainClientDto {
  clientIp: string;
  queryCount: number;
  lastSeen: string;
}
export interface DnsClientDomainDto {
  domain: string;
  queryCount: number;
  topQueryType: string;
  lastSeen: string;
}
export interface DnsPagedResult<T> {
  items: T[];
  totalCount: number;
  page: number;
  pageSize: number;
}

export interface DnsDomainInfoDto {
  countryCode: string;
  countryName: string;
  asName: string;
  asDomain: string;
}

export interface AlertRuleDto {
  id: string;
  name: string;
  eventType: string;
  channel: string;
  threshold: number | null;
  cooldownMinutes: number;
  enabled: boolean;
  createdAt: string;
}

export type WatchdogCheckType = 'Dns' | 'Ping';

export type WatchdogEventKind =
  | 'Baseline'
  | 'DnsChanged'
  | 'LatencyChanged'
  | 'Unreachable'
  | 'Recovered';

export interface WatchdogTargetDto {
  id: string;
  label: string;
  hostname: string;
  checkType: WatchdogCheckType;
  dnsServer: string | null;
  checkIntervalSeconds: number;
  enabled: boolean;
  sortOrder: number;
  latencyWindowMinutes: number;
  latencyChangePercent: number;
  lastValue: string | null;
  lastLatencyMs: number | null;
  lastSuccess: boolean;
  lastError: string | null;
  lastCheckedAt: string | null;
  lastChangedAt: string | null;
}

export interface WatchdogTargetCreateDto {
  label: string;
  hostname: string;
  checkType: WatchdogCheckType;
  dnsServer?: string | null;
  checkIntervalSeconds?: number;
  sortOrder?: number;
  latencyWindowMinutes?: number;
  latencyChangePercent?: number;
}

export interface WatchdogTargetUpdateDto {
  label?: string;
  hostname?: string;
  checkType?: WatchdogCheckType;
  dnsServer?: string | null;
  checkIntervalSeconds?: number;
  sortOrder?: number;
  latencyWindowMinutes?: number;
  latencyChangePercent?: number;
  enabled?: boolean;
}

export interface WatchdogEventDto {
  id: number;
  targetId: string;
  targetLabel: string;
  hostname: string;
  checkType: WatchdogCheckType;
  kind: WatchdogEventKind;
  previousValue: string | null;
  currentValue: string | null;
  message: string;
  timestamp: string;
}

export interface WatchdogCheckPointDto {
  timestamp: string;
  success: boolean;
  latencyMs: number | null;
  value: string | null;
  error: string | null;
}

export interface WatchdogSummaryDto {
  totalTargets: number;
  enabledTargets: number;
  failingTargets: number;
  changesInRange: number;
}

export interface WatchdogOverviewDto {
  summary: WatchdogSummaryDto;
  targets: WatchdogTargetDto[];
  events: WatchdogEventDto[];
}

export interface AlertRuleCreateDto {
  name: string;
  eventType: string;
  channel: string;
  threshold?: number;
  cooldownMinutes?: number;
}

export interface AlertNotificationDto {
  id: number;
  eventType: string;
  channel: string;
  message: string;
  delivered: boolean;
  error: string | null;
  createdAt: string;
}

export interface AuditEntryDto {
  id: number;
  username: string | null;
  action: string;
  entityType: string;
  entityId: string | null;
  details: string | null;
  ipAddress: string | null;
  timestamp: string;
}

export interface AuditPageDto {
  entries: AuditEntryDto[];
  total: number;
  page: number;
  pageSize: number;
}

export interface FirmwareReleaseDto {
  channel: string;
  version: string;
  changelogUrl: string | null;
  checkedAt: string;
}

export interface FirmwareDeviceDto {
  deviceId: string;
  name: string;
  currentVersion: string;
  model: string | null;
}

export interface FirmwareStatusDto {
  latestStable: string | null;
  latestLts: string | null;
  releases: FirmwareReleaseDto[];
  outdatedDevices: FirmwareDeviceDto[];
}

export interface TopologyNodeDto {
  id: string;
  name: string;
  host: string;
  deviceType: string;
  status: string;
  model: string | null;
  isDiscovered: boolean;
  icon: string | null;
  macVendor: string | null;
  vlanId: number | null;
}

export interface TopologyLinkDto {
  sourceDeviceId: string;
  localInterface: string;
  targetDeviceId: string | null;
  effectiveTargetId: string | null;
  remoteIdentity: string | null;
  remoteIp: string | null;
  remoteInterface: string | null;
  remotePlatform: string | null;
  lastSeenAt: string;
  taggedVlans: number[] | null;
  untaggedVlans: number[] | null;
  isVpn: boolean;
}

export interface TopologyVlanDto {
  id: number;
  name: string;
}

export interface TopologyDto {
  nodes: TopologyNodeDto[];
  links: TopologyLinkDto[];
  vlans: TopologyVlanDto[];
}

export interface DashboardLayoutDto {
  layoutJson: string;
}

// === Cloudflare Domain Intel ===

export interface CloudflareConfigDto {
  configured: boolean;
  accountId?: string;
  enabled?: boolean;
  createdAt?: string;
}

export interface CloudflareConfigUpsertDto {
  accountId: string;
  apiToken: string;
  enabled?: boolean;
}

export interface DomainCategoryDto {
  id: number;
  name: string;
  superCategoryId?: number;
}

export interface DomainIntelResultDto {
  domain: string;
  /** Content categories: what the site is about */
  categories: DomainCategoryDto[];
  /** Cloudflare security verdicts (Malware, Phishing, Command and Control…); empty for clean domains */
  riskTypes: DomainCategoryDto[];
  popularityRank?: number;
  riskScore?: number;
  application?: string;
}
