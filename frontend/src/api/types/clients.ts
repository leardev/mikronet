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
