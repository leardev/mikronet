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
  /** Device type shown: the one an admin picked, else the server's guess (data/device-types.json), else "unknown". */
  icon: string;
  /** Where `icon` comes from: picked by an admin, guessed, or nothing known. */
  iconSource: 'manual' | 'auto' | 'none';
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
  /** Shown on the "Who's home" page (an admin opted this device in). */
  trackPresence: boolean;
  /** Who the device belongs to on the "Who's home" page. */
  person: string | null;
}

export interface ClientUpdateDto {
  displayName?: string;
  /** A device type; "unknown" returns to the automatic guess. */
  icon?: string;
  trackPresence?: boolean;
  /** Empty clears it. */
  person?: string;
}

export interface PresenceInterval {
  from: string;
  to: string;
}

export interface PresenceDeviceDto {
  clientId: number;
  name: string;
  icon: string;
  home: boolean;
  lastSeenAt: string;
  isRandomizedMac: boolean;
  intervals: PresenceInterval[];
}

export interface PresencePersonDto {
  /** Unique per group: "person:<name>" or "client:<id>" for a device without a person. */
  key: string;
  name: string;
  home: boolean;
  /** When home: when the current stay began (no earlier than the range). When away: when a device was last seen. */
  since: string | null;
  intervals: PresenceInterval[];
  devices: PresenceDeviceDto[];
}

export interface PresenceDto {
  awayAfterMinutes: number;
  from: string;
  to: string;
  people: PresencePersonDto[];
}

/** Whose history: the devices on "Who's home", or every known client. */
export type StayScope = 'tracked' | 'all';

/** One row of the presence history: a device's sessions with the short gaps between them joined. */
export interface PresenceStayDto {
  clientId: number;
  name: string;
  icon: string;
  macAddress: string;
  person: string | null;
  /** May be before the requested range. */
  from: string;
  /** null while the device is still home. */
  to: string | null;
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
