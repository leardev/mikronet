const BASE = '/api/v1';

async function fetchJson<T>(url: string): Promise<T> {
  const res = await fetch(`${BASE}${url}`);
  if (!res.ok) throw new Error(`API error: ${res.status}`);
  return res.json();
}

async function postJson<T>(url: string, body: unknown): Promise<T> {
  const res = await fetch(`${BASE}${url}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
  if (!res.ok) throw new Error(`API error: ${res.status}`);
  return res.json();
}

async function putJson<T>(url: string, body: unknown): Promise<T> {
  const res = await fetch(`${BASE}${url}`, {
    method: 'PUT',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
  if (!res.ok) throw new Error(`API error: ${res.status}`);
  return res.json();
}

async function deleteReq(url: string): Promise<void> {
  const res = await fetch(`${BASE}${url}`, { method: 'DELETE' });
  if (!res.ok) throw new Error(`API error: ${res.status}`);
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
  source: string;
}

export interface WanInfoDto {
  ipAddress: string | null;
  gateway: string | null;
  dns1: string | null;
  dns2: string | null;
  ispName: string | null;
  interface: string | null;
  uptimeSeconds: number | null;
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

export interface TrafficByApplicationDto {
  application: string;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  percentage: number;
}

export interface TrafficSummaryDto {
  totalTxBytes: number;
  totalRxBytes: number;
  applications: TrafficByApplicationDto[];
}

export interface GeoTrafficCountryDto {
  countryCode: string;
  countryName: string | null;
  txBytes: number;
  rxBytes: number;
  connectionCount: number;
}

export interface ArpEntryDto {
  id: number;
  deviceId: string;
  deviceName: string;
  ipAddress: string;
  macAddress: string;
  interface: string | null;
  hostname: string | null;
  isComplete: boolean;
  lastSeenAt: string;
}

export interface DeviceCreateDto {
  name: string;
  host: string;
  port: number;
  username: string;
  password: string;
  deviceType: string;
}

// === UniFi Integration Types ===

export interface UnifiConfigDto {
  id: string;
  apiHost: string;
  siteName: string | null;
  enabled: boolean;
  pollingIntervalSeconds: number;
  connectionStatus: string;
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

// API functions
export const api = {
  getDashboard: () => fetchJson<DashboardDto>('/dashboard'),
  getDevices: () => fetchJson<DeviceDto[]>('/devices'),
  getDevice: (id: string) => fetchJson<DeviceDto>(`/devices/${id}`),
  createDevice: (dto: DeviceCreateDto) => postJson<DeviceDto>('/devices', dto),
  updateDevice: (id: string, dto: Partial<DeviceCreateDto>) => putJson<DeviceDto>(`/devices/${id}`, dto),
  deleteDevice: (id: string) => deleteReq(`/devices/${id}`),

  getLatencyHosts: () => fetchJson<MonitoredHostDto[]>('/latency/hosts'),
  getLatencyDetail: (id: string, hours?: number) =>
    fetchJson<LatencyHostDetailDto>(`/latency/hosts/${id}${hours ? `?hours=${hours}` : ''}`),
  createLatencyHost: (dto: { label: string; host: string; sortOrder: number }) =>
    postJson<MonitoredHostDto>('/latency/hosts', dto),
  deleteLatencyHost: (id: string) => deleteReq(`/latency/hosts/${id}`),

  getTrafficApplications: (hours?: number, deviceId?: string) => {
    const params = new URLSearchParams();
    if (hours) params.set('hours', String(hours));
    if (deviceId) params.set('deviceId', deviceId);
    const qs = params.toString();
    return fetchJson<TrafficSummaryDto>(`/traffic/applications${qs ? `?${qs}` : ''}`);
  },
  getGeoTraffic: (hours?: number) =>
    fetchJson<GeoTrafficCountryDto[]>(`/traffic/geo${hours ? `?hours=${hours}` : ''}`),

  getClients: (deviceId?: string, search?: string) => {
    const params = new URLSearchParams();
    if (deviceId) params.set('deviceId', deviceId);
    if (search) params.set('search', search);
    const qs = params.toString();
    return fetchJson<ArpEntryDto[]>(`/clients${qs ? `?${qs}` : ''}`);
  },

  // === UniFi Integration ===
  getUnifiConfig: () => fetchJson<UnifiConfigDto | null>('/unifi/config'),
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
  syncUnifi: () => postJson<{ devices: number; clients: number; networks: number }>('/unifi/sync', {}),
  getUnifiDevices: () => fetchJson<UnifiDeviceDto[]>('/unifi/devices'),
  getUnifiClients: () => fetchJson<UnifiClientDto[]>('/unifi/clients'),
  getUnifiNetworks: () => fetchJson<UnifiNetworkDto[]>('/unifi/networks'),
};
