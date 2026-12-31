import type { TokenSource } from './settings';

export type IdsSeverity = 'info' | 'warning' | 'critical';

export interface IdsEvidenceDto {
  time: string;
  clientIp: string | null;
  peerIp: string | null;
  port: number | null;
  protocol: string | null;
  domain: string | null;
  application: string | null;
  txBytes: number | null;
  rxBytes: number | null;
  connections: number | null;
  state: string | null;
  country: string | null;
  note: string | null;
}

export interface IdsIncidentDto {
  id: number;
  ruleId: string;
  ruleTitle: string;
  source: string;
  severity: IdsSeverity;
  title: string;
  detail: string;
  deviceId: string | null;
  clientKey: string | null;
  clientIp: string | null;
  clientMac: string | null;
  clientName: string | null;
  clientId: number | null;
  peerIp: string | null;
  peerDomain: string | null;
  port: number | null;
  protocol: string | null;
  /** Whether the peer connected to the client; null when unknown. */
  inbound: boolean | null;
  /** Whether the service it is about is marked as public. */
  servicePublic: boolean;
  firstSeenAt: string;
  lastSeenAt: string;
  resolvedAt: string | null;
  isOpen: boolean;
  hitCount: number;
  peakMetric: number | null;
  acknowledgedAt: string | null;
  acknowledgedBy: string | null;
}

export interface IdsIncidentDetailDto {
  incident: IdsIncidentDto;
  evidence: IdsEvidenceDto[];
}

export interface IdsCountDto {
  key: string;
  label: string;
  count: number;
}

export interface IdsTimelineBucketDto {
  time: string;
  info: number;
  warning: number;
  critical: number;
}

export interface IdsSummaryDto {
  openCritical: number;
  openWarning: number;
  openInfo: number;
  unacknowledged: number;
  inRange: number;
  byRule: IdsCountDto[];
  byClient: IdsCountDto[];
  timeline: IdsTimelineBucketDto[];
}

export interface IdsLiveFindingDto {
  key: string;
  ruleId: string;
  /** Catalog title of the rule, e.g. "Risky service over the internet". */
  ruleTitle: string;
  /** Why it fired: matched conditions with the flow's values, thresholds passed, severity changes. */
  why: string[];
  severity: IdsSeverity;
  title: string;
  detail: string;
  clientKey: string | null;
  clientIp: string | null;
  clientName: string | null;
  peerIp: string | null;
  peerDomain: string | null;
  port: number | null;
  flowIds: string[];
  incidentId: number | null;
  /** False for hints shown live but never recorded. */
  persisted: boolean;
}

export interface IdsRuleDto {
  id: string;
  title: string;
  source: string;
  defaultSeverity: IdsSeverity;
  description: string;
  muted: boolean;
  /** False when switched off in the rules file. */
  enabled: boolean;
  /** True when the override rules file changes this rule. */
  customized: boolean;
}

export interface IdsRuleFileStatusDto {
  /** Override file path (Ids:RulesFile); null when none is configured. */
  path: string | null;
  exists: boolean;
  loadedAt: string;
  fileModifiedAt: string | null;
  /** Why the override file was rejected; the previous rules stay active. */
  error: string | null;
  customizedRules: string[];
}

export type IdsMuteDirection = 'inbound' | 'outbound';

export interface IdsSuppressionDto {
  id: string;
  name: string | null;
  enabled: boolean;
  /** Empty means any rule. */
  ruleIds: string[];
  /** Client MACs or IPs; empty means any client. */
  clients: string[];
  /** IP, or hostname including its subdomains. */
  peer: string | null;
  /** Destination ports, e.g. "22,80,6000-6100". */
  ports: string | null;
  sourcePorts: string | null;
  protocol: string | null;
  /** Null for both directions. */
  direction: IdsMuteDirection | null;
  /** Findings above this severity are not muted; null mutes every severity. */
  maxSeverity: IdsSeverity | null;
  reason: string | null;
  createdBy: string | null;
  createdAt: string;
  expiresAt: string | null;
}

export interface IdsSuppressionSaveDto {
  name?: string | null;
  enabled?: boolean;
  ruleIds?: string[];
  clients?: string[];
  peer?: string | null;
  ports?: string | null;
  sourcePorts?: string | null;
  protocol?: string | null;
  direction?: IdsMuteDirection | null;
  maxSeverity?: IdsSeverity | null;
  reason?: string | null;
  /** Null mutes until removed. */
  durationHours?: number | null;
  /** On update: leave the expiry unchanged. */
  keepExpiry?: boolean;
  acknowledgeOpen?: boolean;
}

/** A port on a client; `client` is the IP address the service answers on. */
export interface ServiceKey {
  client: string;
  protocol: string;
  port: number;
}

export interface PublicServiceSaveDto extends ServiceKey {
  public: boolean;
}

/** Names an address and port, for TCP and UDP; an empty name removes it. */
export interface ServiceNameSaveDto {
  client: string;
  port: number;
  name: string;
}

export interface PortForwardDto {
  deviceName: string | null;
  /** TCP or UDP; null forwards both. */
  protocol: string | null;
  externalAddress: string | null;
  /** The port or range visitors use, which services go by; null forwards all of them. */
  externalPorts: string | null;
  /** An address, or a range of them. */
  clientIp: string;
  /** Null for the same ports as outside. */
  clientPorts: string | null;
  /** The only visitors it is open to: an address, a network or an address list on the router. */
  sources: string | null;
  comment: string | null;
  /** Added by UPnP or another service on the router. */
  dynamic: boolean;
}

export interface PublishedServiceDto {
  /** The MAC of the host that has the address, or the address when none is known. */
  clientKey: string;
  clientId: number | null;
  clientName: string | null;
  /** The address the service goes by; a range for a forward to several. */
  clientIp: string;
  /** The name of the entry under Settings if the address is a shared one, which moves between hosts. */
  sharedName: string | null;
  /** The same for all services of one host. */
  hostKey: string;
  /** What an admin calls this address and port. */
  name: string | null;
  /** Null when a port forward covers TCP and UDP. */
  protocol: string | null;
  /** Null for a forwarded range nobody used yet. */
  port: number | null;
  application: string | null;
  visitors: number;
  txBytes: number;
  rxBytes: number;
  lastSeenAt: string | null;
  /** The countries most of the traffic came from. */
  countries: { countryCode: string; totalBytes: number }[];
  countryCount: number;
  portForwards: PortForwardDto[];
  public: { by: string | null; at: string } | null;
}

export interface PublishedServicesDto {
  services: PublishedServiceDto[];
  /** Traffic of the smaller visitors, stored without its port. */
  otherBytes: number;
  /** Only the busiest services are listed. */
  truncated: boolean;
  /** Routers whose port forwards haven't been read yet. */
  unreadRouters: string[];
}

export interface ServiceVisitorDto {
  domain: string | null;
  ip: string | null;
  asn: string | null;
  countryCode: string | null;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  lastSeenAt: string;
}

export interface IdsFeedDto {
  id: string;
  name: string;
  description: string;
  kind: 'Ip' | 'Domain';
  severity: IdsSeverity;
  infoUrl: string;
  enabled: boolean;
  entries: number;
  updatedAt: string | null;
  error: string | null;
  /** abuse.ch lists only download with a (free) Auth-Key */
  requiresAuthKey: boolean;
  hasAuthKey: boolean;
  authKeySource: TokenSource;
}

export interface IdsSettingsDto {
  addressListPatterns: string[];
}

export interface IdsIncidentFilter {
  hours?: number;
  severity?: IdsSeverity | null;
  rule?: string[];
  client?: string | null;
  status?: 'open' | 'resolved' | 'all';
  unacknowledged?: boolean;
  search?: string | null;
}
