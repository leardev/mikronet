export interface UnifiConfigDto {
  id: string;
  apiHost: string;
  siteName: string | null;
  enabled: boolean;
  pollingIntervalSeconds: number;
  /** Pending, Connected, Error or CertificateChanged */
  connectionStatus: string;
  /** Pin the console's self-signed certificate instead of checking it against trusted CAs */
  trustSelfSignedCert: boolean;
  /** SHA-256 (hex) of the pinned certificate; null until the first connection pins it */
  tlsFingerprint: string | null;
  createdAt: string;
  lastPolledAt: string | null;
}

export interface UnifiConfigCreateDto {
  apiHost: string;
  apiKey: string;
  siteName?: string;
  pollingIntervalSeconds?: number;
  trustSelfSignedCert?: boolean;
  tlsFingerprint?: string;
}

export interface UnifiConfigUpdateDto {
  apiHost?: string;
  apiKey?: string;
  siteName?: string;
  enabled?: boolean;
  pollingIntervalSeconds?: number;
  trustSelfSignedCert?: boolean;
  tlsFingerprint?: string;
  forgetPin?: boolean;
}

/** Settings to fetch the sites with before they are saved. An empty key means the saved one (same host only). */
export interface UnifiSitesRequestDto {
  apiHost: string;
  apiKey: string;
  trustSelfSignedCert: boolean;
  tlsFingerprint?: string;
}

export interface UnifiSitesDto {
  sites: UnifiSiteDto[];
  /** In pinned mode: the certificate the console presented */
  certificateFingerprint: string | null;
  /** The saved key was withheld because no certificate was expected; `sites` is empty */
  certificateUnconfirmed: boolean;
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
