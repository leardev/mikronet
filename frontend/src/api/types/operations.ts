import type { IssueArea, Severity } from './devices';

export type ProblemStatus = 'open' | 'resolved' | 'all';

export interface Problem {
  id: number;
  type: 'device-down' | 'device-issue' | 'latency' | 'watchdog' | 'internet';
  area: IssueArea | null;
  severity: Severity;
  title: string;
  detail: string;
  deviceId: string | null;
  deviceName: string | null;
  parentId: number | null;
  startedAt: string;
  resolvedAt: string | null;
  occurrences: number;
  inMaintenance: boolean;
  acknowledgedAt: string | null;
  acknowledgedBy: string | null;
  affectedClients: number;
  /** The device page tab of the item and the parameter that selects it there, e.g. `vpn` and `peer=wg1` (device issues only) */
  tab: string | null;
  itemParam: string | null;
  children: Problem[];
}

export interface ProblemList { items: Problem[]; truncated: boolean }

/** Open, unacknowledged problems that no other open problem explains */
export interface ProblemSummary { critical: number; warning: number }

export interface ProblemDetail {
  incident: Problem;
  cause: Problem | null;
  affectedClients: { id: number; name: string }[];
  /** Router configuration changes in the hour before the problem */
  configChanges: ConfigChangeSet[];
}

export interface ConfigChange {
  menu: string;
  kind: 'added' | 'removed' | 'changed' | 'moved';
  item: string;
  fields: { name: string; from: string | null; to: string | null }[];
}

/** Changes found by one check, made between `after` and `detectedAt` */
export interface ConfigChangeSet {
  id: number;
  deviceId: string;
  deviceName: string;
  after: string;
  detectedAt: string;
  changes: ConfigChange[];
  /** Can exceed `changes.length`: only the first ones are kept */
  changeCount: number;
}

export interface DeviceConfigHistory {
  supported: boolean;
  intervalSeconds: number;
  firstReadAt: string | null;
  checkedAt: string | null;
  /** Menus the API user may not read */
  unreadable: string[];
  changeSets: ConfigChangeSet[];
}

export interface MaintenanceSave {
  name: string;
  startsAt: string;
  endsAt: string;
  allDevices: boolean;
  deviceIds: string[];
}

export interface MaintenanceWindow extends MaintenanceSave {
  id: string;
  createdBy: string | null;
  createdAt: string;
}

export interface AuditEntryDto {
  id: number;
  username: string | null;
  action: string;
  entityType: string;
  entityId: string | null;
  details: string | null;
  ipAddress: string | null;
  timestamp: string;
}
