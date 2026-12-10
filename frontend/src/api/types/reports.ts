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
