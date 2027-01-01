/** Where a token of an outside service comes from; one set in the server environment wins. */
export type TokenSource = 'env' | 'settings' | 'none';

/** The IPinfo token itself is never returned. */
export interface GeoIpStatusDto {
  tokenSource: TokenSource;
  databaseLoaded: boolean;
  databaseUpdatedAt: string | null;
  /** Why the last download failed */
  downloadError: string | null;
}

/** The installed MikroNet compared with the latest release on GitHub, as of the last check. */
export interface UpdateStatusDto {
  enabled: boolean;
  /** pending: not checked yet; unknown: this build's commit isn't known, so it can't be compared */
  status: 'off' | 'pending' | 'current' | 'available' | 'unknown';
  /** null for a build that isn't a release */
  currentVersion: string | null;
  commit: string | null;
  latestVersion: string | null;
  releasedAt: string | null;
  releaseUrl: string | null;
  checkedAt: string | null;
  /** Why the last check failed */
  error: string | null;
}

/** The guided first-run setup: pending until an admin finishes it or puts it off. */
export type SetupState = 'pending' | 'completed' | 'dismissed';

export interface SetupStateDto {
  state: SetupState;
}

export interface AppSettingsDto {
  dnsEnrichment: boolean;
  dnsLocalDomains: string[];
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
  retentionHardwareHealthDays: number;
  retentionPortStatsDays: number;
  retentionCountersDays: number;
  retentionDeviceEventsDays: number;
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
  dnsLocalDomains?: string[];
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
  retentionHardwareHealthDays?: number;
  retentionPortStatsDays?: number;
  retentionCountersDays?: number;
  retentionDeviceEventsDays?: number;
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

/** Display name of this installation (sidebar, browser tab, login screen) */
export interface BrandingDto {
  instanceName: string;
}

/** A password-encrypted settings backup, as written to the file (binary fields are base64) */
export interface SettingsBackupDto {
  format: 'mikronet-settings-backup';
  version: number;
  kdf: string;
  iterations: number;
  salt: string;
  iv: string;
  data: string;
  mac: string;
}

export interface SettingsExportResultDto {
  backup: SettingsBackupDto;
  /** False while sign-in is off (unless the server allows it): no passwords, tokens, users or API keys in the file */
  secretsIncluded: boolean;
  /** Devices and services whose stored password or key couldn't be decrypted; the file has none for them */
  unreadablePasswords: string[];
  /** Entries and settings the file lacks because an import would refuse them, e.g. "latency target https://x" */
  leftOut: string[];
}

export interface SettingsImportResultDto {
  devicesAdded: number;
  devicesUpdated: number;
  alertRulesRestored: number;
  settingsRestored: number;
  usersRestored: number;
  /** Everything else in the file: shared addresses, targets, mutes, API keys, client names … */
  otherEntriesRestored: number;
  /** False when the file has no secrets: the passwords and alert secrets stored here were kept */
  secretsIncluded: boolean;
}

/** Addresses that move between hosts on purpose, such as those of a load balancer. */
export interface SharedAddressDto {
  id: string;
  name: string;
  /** Addresses, networks and ranges, IPv4 or IPv6. */
  addresses: string[];
  /** The hosts that answered for them in the last 24 hours, those that have one now first; at most 100. */
  holders: { ip: string; mac: string; clientId: number | null; clientName: string | null; lastSeenAt: string; isCurrent: boolean }[];
  holderCount: number;
}

export type SharedAddressSaveDto = Pick<SharedAddressDto, 'name' | 'addresses'>;
