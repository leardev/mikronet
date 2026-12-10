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
