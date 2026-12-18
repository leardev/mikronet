export interface DeviceDto {
  id: string;
  name: string;
  host: string;
  port: number;
  username: string;
  deviceType: string;
  status: string;
  model: string | null;
  firmwareVersion: string | null;
  macAddress: string | null;
  serialNumber: string | null;
  cpuUsage: number | null;
  memoryUsed: number | null;
  memoryTotal: number | null;
  uptimeSeconds: number | null;
  createdAt: string;
  lastSeenAt: string | null;
  lanInterfaceList: string | null;
  wanInterfaceList: string | null;
  pollingIntervalSeconds: number;
  source: string;
  useTls: boolean;
  tlsVerifyMode: TlsVerifyMode | '';
  /** Lowercase hex SHA-256 of the pinned certificate */
  tlsFingerprint: string | null;
  tlsPinnedAt: string | null;
  tlsPinnedBy: 'user' | 'auto' | null;
  /** Set while a pinned device presents a different certificate (polling stopped) */
  tlsPresentedFingerprint: string | null;
  tlsCaCertificate: string | null;
  tlsVersion: string | null;
  tlsCertificate: CertificateInfo | null;
  lastError: string | null;
  lastErrorKind: string | null;
  issues: IssueSummary;
  insightsState: 'ok' | 'stale' | 'waiting' | 'unsupported';
  areas: Record<InsightTab, TabAvailability>;
  areaCounts: Partial<Record<InsightTab, number>>;
  areaUpdatedAt: Partial<Record<InsightTab, string>>;
}

export type TlsVerifyMode = 'Pinned' | 'Ca';

export type InsightTab = 'health' | 'ports' | 'vpn' | 'routing' | 'queues' | 'firewall';

export type TabAvailability = 'available' | 'not_configured' | 'not_collected' | 'unsupported' | 'unavailable' | 'waiting';

export type IssueArea = 'hardware' | 'poe' | 'optics' | 'port_errors' | 'link_flap' | 'link_speed' | 'vpn' | 'routing' | 'ip_conflict' | 'dhcp';

export type Severity = 'warning' | 'critical';

/** Evaluated state of an item */
export type ItemState = 'normal' | 'warning' | 'critical' | 'info';

export interface IssueSummary {
  worst: Severity | null;
  count: number;
  top: { area: IssueArea; title: string } | null;
}

export interface CertificateInfo {
  fingerprintSha256: string;
  subject: string;
  issuer: string;
  selfSigned: boolean;
  notBefore: string | null;
  notAfter: string | null;
  sans: string[];
}

export interface Issue {
  id: string;
  deviceId: string;
  area: IssueArea;
  severity: Severity;
  title: string;
  item: string;
  label: string;
  since: string;
  /** 'overview' for network issues (duplicate IP, unknown DHCP server) */
  tab: InsightTab | 'overview';
  itemParam: string | null;
}

export interface FleetIssues {
  routerOsDevices: number;
  offlineNotChecked: number;
  issues: (Issue & { deviceName: string; deviceType: string })[];
}

export interface DeviceEvent {
  at: string;
  area: string;
  item: string;
  label: string;
  from: string;
  to: string;
  value: number | null;
  unit: string | null;
  message: string;
}

export type AreaStatus = 'ok' | 'waiting' | 'not_configured' | 'not_collected' | 'unsupported' | 'unavailable';

export interface AreaMeta {
  status: AreaStatus;
  reason: string | null;
  updatedAt: string | null;
  intervalSeconds: number;
  lastError: { message: string | null; at: string } | null;
}

export interface Pair { warn: number; crit: number }

export interface HealthSensor {
  key: string;
  label: string;
  group: 'temperature' | 'power' | 'fans' | 'other';
  kind: string;
  unit: string;
  value: number | null;
  text: string | null;
  state: ItemState | 'ignored';
  thresholds: Pair | null;
  ignored: boolean;
}

export interface DeviceHealth {
  meta: AreaMeta;
  state: 'normal' | 'warning' | 'critical' | 'unknown';
  deviceOnline: boolean;
  sensors: HealthSensor[];
}

export interface HealthHistory {
  bucketSeconds: number;
  series: { key: string; label: string; group: string; unit: string; points: [number, number, number][] }[];
}

export interface PortCounter { total: number | null; lastHour: number; last24h: number }

export interface PortOptics {
  present: boolean;
  ddm: boolean;
  vendor?: string | null;
  partNumber?: string | null;
  serial?: string | null;
  moduleType?: string | null;
  wavelengthNm?: number | null;
  temperatureC?: number | null;
  supplyVoltage?: number | null;
  txBiasMa?: number | null;
  txPowerDbm?: number | null;
  rxPowerDbm?: number | null;
  thresholds?: { rxWarn: number; rxCrit: number; tempWarn: number; tempCrit: number; voltLow: number; voltHigh: number; source: 'module' | 'default' };
  states?: { rx: ItemState; tx: ItemState; temp: ItemState; voltage: ItemState; bias: ItemState };
  evaluated?: boolean;
}

export interface DevicePort {
  name: string;
  kind: string;
  comment: string | null;
  physical: boolean;
  hasSfpCage: boolean;
  hasPoe: boolean;
  running: boolean;
  disabled: boolean;
  rate: string | null;
  fullDuplex: boolean | null;
  rxBps: number | null;
  txBps: number | null;
  errors: Record<'rxErrors' | 'txErrors' | 'fcsErrors' | 'rxDrops' | 'txDrops' | 'linkDowns', PortCounter>;
  errorsLastHour: number;
  errorsRising: boolean;
  countersResetAt: string | null;
  lastLinkDown: string | null;
  poe: { mode: string | null; status: string | null; label: string; state: ItemState; voltage: number | null; currentMa: number | null; powerW: number | null } | null;
  optics: PortOptics | null;
  state: 'normal' | 'warning' | 'critical' | 'no_link' | 'disabled';
  issueTitles: string[];
}

export interface DevicePorts {
  meta: AreaMeta;
  poe: { supported: boolean; totalW: number | null; budgetW: number | null; meta: AreaMeta };
  ports: DevicePort[];
}

export interface PortHistory {
  bucketSeconds: number;
  rxPowerDbm: [number, number][] | null;
  txPowerDbm: [number, number][] | null;
  errors: [number, number, number, number][];
  linkDowns: [number, number][];
}

export interface WireGuardPeerDto {
  id: string;
  interface: string | null;
  name: string;
  publicKeyShort: string | null;
  endpoint: string | null;
  endpointConfigured: boolean;
  allowedAddress: string[];
  lastHandshakeSecs: number | null;
  rxBytes: number | null;
  txBytes: number | null;
  disabled: boolean;
  state: 'up' | 'down' | 'idle' | 'never' | 'disabled';
  downSince: string | null;
}

export interface IpsecPeerDto {
  id: string;
  name: string;
  remoteAddress: string | null;
  localAddress: string | null;
  state: string | null;
  passive: boolean;
  uptimeSecs: number | null;
  rxBytes: number | null;
  txBytes: number | null;
  configured: boolean;
  uiState: 'established' | 'not_connected' | 'waiting' | 'other';
  downSince: string | null;
}

export interface PppSessionDto { name: string; service: string | null; callerId: string | null; address: string | null; uptimeSecs: number | null }

export interface DeviceVpn {
  meta: AreaMeta;
  wireguard: { meta: AreaMeta; peers: WireGuardPeerDto[] };
  ipsec: { meta: AreaMeta; peers: IpsecPeerDto[] };
  ppp: { meta: AreaMeta; total: number; page: number; pageSize: number; sessions: PppSessionDto[] };
}

export interface BgpSessionDto {
  name: string;
  remoteAddress: string | null;
  remoteAs: string | null;
  state: string;
  uptimeSecs: number | null;
  prefixesReceived: number | null;
  prefixesSent: number | null;
  disabled: boolean;
  everEstablished: boolean;
  downSince: string | null;
  uiState: 'established' | 'down' | 'disabled';
}

export interface OspfNeighborDto {
  routerId: string;
  address: string | null;
  interface: string | null;
  state: string;
  adjacencySecs: number | null;
  stateChanges: number | null;
  lostAt: string | null;
  uiState: 'full' | 'two_way' | 'forming' | 'lost';
}

export interface DeviceRouting {
  meta: AreaMeta;
  bgp: { meta: AreaMeta; sessions: BgpSessionDto[] };
  ospf: { meta: AreaMeta; neighbors: OspfNeighborDto[] };
}

export interface QueueDto {
  id: string;
  name: string;
  kind: 'simple' | 'tree';
  target: string | null;
  comment: string | null;
  maxLimitUp: number | null;
  maxLimitDown: number | null;
  rateUp: number | null;
  rateDown: number | null;
  droppedUp: number | null;
  droppedDown: number | null;
  queuedPackets: number | null;
  disabled: boolean;
  droppedLastHour: number | null;
  usageUpPct?: number | null;
  usageDownPct?: number | null;
  usagePct?: number | null;
  parent?: string | null;
  depth?: number;
}

export interface DeviceQueues {
  meta: AreaMeta;
  simple: { meta: AreaMeta; items: QueueDto[] };
  tree: { meta: AreaMeta; items: QueueDto[] };
}

export interface FirewallRuleDto {
  id: string;
  position: number;
  chain: string;
  action: string;
  jumpTarget: string | null;
  comment: string | null;
  summary: string;
  packets: number | null;
  bytes: number | null;
  packetsWindow: number | null;
  bytesWindow: number | null;
  disabled: boolean;
  dynamic: boolean;
  neverHit: boolean;
}

export interface DeviceFirewall {
  meta: AreaMeta;
  watchingSince: string | null;
  countersResetAt: string | null;
  windowHours: number;
  totalHitsWindow: number | null;
  rules: FirewallRuleDto[];
}

export interface MonitoringThresholds {
  cpuTemp: Pair;
  boardTemp: Pair;
  sfpTemp: Pair;
  rxPowerDbm: Pair;
  errorsPerHour: Pair;
  flapsPerHour: Pair;
  wireguardDownAfterSeconds: number;
}

export interface TestConnectionRequest {
  deviceId?: string;
  host: string;
  port: number;
  useTls: boolean;
  tlsVerifyMode: TlsVerifyMode;
  tlsCaCertificate?: string | null;
  username: string;
  password?: string;
}

export type TestConnectionResult =
  | { ok: true; tlsVersion: string | null; routerOsVersion: string | null; identity: string | null; certificate: CertificateInfo | null }

  | { ok: false; error: { code: string; message: string; detail: string | null }; certificate: CertificateInfo | null };

export interface DeviceTls {
  pinned: (Partial<CertificateInfo> & { fingerprintSha256: string; pinnedAt: string | null; pinnedBy: string | null }) | null;
  presented: (Partial<CertificateInfo> & { fingerprintSha256: string; firstSeenAt: string | null }) | null;
}

export interface DeviceCreateDto {
  name: string;
  host: string;
  port: number;
  username: string;
  password: string;
  deviceType: string;
  pollingIntervalSeconds?: number;
  lanInterfaceList?: string | null;
  wanInterfaceList?: string | null;
  useTls?: boolean;
  tlsVerifyMode?: TlsVerifyMode;
  tlsCaCertificate?: string | null;
  /** Pin this fingerprint now (confirmed by a connection test) */
  expectedFingerprint?: string | null;
  /** Edit only: drop the pinned certificate */
  forgetPin?: boolean;
}

export interface FirmwareReleaseDto {
  channel: string;
  version: string;
  changelogUrl: string | null;
  checkedAt: string;
}

export interface FirmwareDeviceDto {
  deviceId: string;
  name: string;
  currentVersion: string;
  model: string | null;
}

export interface FirmwareStatusDto {
  latestStable: string | null;
  latestLts: string | null;
  releases: FirmwareReleaseDto[];
  outdatedDevices: FirmwareDeviceDto[];
}
