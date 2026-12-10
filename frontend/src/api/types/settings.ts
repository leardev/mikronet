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
