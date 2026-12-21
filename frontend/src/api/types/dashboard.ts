import type { DeviceDto } from './devices';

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
  /** ISO 3166-1 alpha-2 country of the internet connection; null when GeoIP does not know it */
  countryCode: string | null;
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
  /** AS organisation of an IP target; null for host names and private addresses */
  asName: string | null;
  asDomain: string | null;
}

export interface MonitoredHostDto {
  id: string;
  label: string;
  host: string;
  enabled: boolean;
  sortOrder: number;
  latestLatencyMs: number | null;
  asName: string | null;
  asDomain: string | null;
}

/** One time slot: the average answered ping, the highest, and whether any timed out. */
export interface LatencyDataPointDto {
  timestamp: string;
  latencyMs: number | null;
  maxLatencyMs: number | null;
  isTimeout: boolean;
}

export interface LatencyHostDetailDto {
  host: MonitoredHostDto;
  /** Over every answered ping in the range; null with fewer than 3. */
  medianMs: number | null;
  p95Ms: number | null;
  measurements: LatencyDataPointDto[];
}

export interface DashboardLayoutDto {
  layoutJson: string;
}
