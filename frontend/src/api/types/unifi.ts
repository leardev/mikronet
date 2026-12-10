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
