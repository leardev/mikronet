export interface TrafficDestinationDto {
  domain: string | null;
  ip: string | null;
  asn: string | null;
  port: number | null;
  protocol: string | null;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  countryCode: string | null;
  /** It connected to one of our own services: a visitor, not a destination. Absent where they aren't told apart. */
  isInbound?: boolean;
}

export interface TrafficPortBreakdownDto {
  port: number;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
}

export interface TrafficByApplicationDto {
  application: string;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  percentage: number;
  topDestinations: TrafficDestinationDto[] | null;
  portBreakdown: TrafficPortBreakdownDto[] | null;
}

export interface TrafficSummaryDto {
  totalTxBytes: number;
  totalRxBytes: number;
  applications: TrafficByApplicationDto[];
}

export interface TrafficByClientDto {
  sourceIp: string;
  hostname: string | null;
  txBytes: number;
  rxBytes: number;
}

export interface ClientTrafficByAppDto {
  application: string;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  percentage: number;
  topDestinations: TrafficDestinationDto[] | null;
}

export interface ClientTrafficSummaryDto {
  totalTxBytes: number;
  totalRxBytes: number;
  applications: ClientTrafficByAppDto[];
  topDestinations: TrafficDestinationDto[];
}

export interface GeoTrafficCountryDto {
  countryCode: string;
  countryName: string | null;
  txBytes: number;
  rxBytes: number;
  connectionCount: number;
}

export interface GeoCountryApplicationDto {
  application: string;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  percentage: number;
}

export interface GeoCountryProtocolDto {
  protocol: string;
  port: number | null;
  name: string;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
}

export interface GeoCountryDetailDto {
  countryCode: string;
  countryName: string | null;
  txBytes: number;
  rxBytes: number;
  connectionCount: number;
  topApplications: GeoCountryApplicationDto[];
  topProtocols: GeoCountryProtocolDto[];
  topDestinations: TrafficDestinationDto[];
}

export interface TrafficSearchAppDto {
  application: string;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  percentage: number;
  destinations: TrafficDestinationDto[];
  clients: TrafficByClientDto[];
}

export interface TrafficSearchResultDto {
  applications: TrafficSearchAppDto[];
}

export interface ActiveGeoCountryDto {
  countryCode: string;
  countryName: string | null;
  connectionCount: number;
  txBytes: number;
  rxBytes: number;
}

export interface ClassificationCandidateDto {
  app: string;
  score: number;
  source: string;
  evidence: string[];
}

export interface ClassificationExplainDto {
  app: string;
  source: string;
  protocol: string;
  port: number | null;
  srcPort: number | null;
  ip: string | null;
  hostname: string | null;
  /** The address record's name when hostname reached it through CNAME records. */
  cnameTarget: string | null;
  /** The name the result is based on: hostname or cnameTarget. */
  matchedName: string | null;
  asName: string | null;
  asDomain: string | null;
  candidates: ClassificationCandidateDto[];
}

export interface ActiveConnectionDto {
  id: string;
  deviceId: string;
  deviceName: string;
  protocol: string;
  clientIp: string;
  clientMac: string | null;
  clientName: string | null;
  clientIcon: string | null;
  clientId: number | null;
  peerIp: string;
  port: number | null;
  sourcePort: number | null;
  domain: string | null;
  /** The address record's name when domain reached it through CNAME records (often a CDN). */
  cnameTarget: string | null;
  application: string;
  asName: string | null;
  asDomain: string | null;
  countryCode: string | null;
  countryName: string | null;
  txBytes: number;
  rxBytes: number;
  totalBytes: number;
  txRate: number;
  rxRate: number;
  connectionCount: number;
  tcpState: string | null;
  isRouterOriginated: boolean;
  isActive: boolean;
  idleSeconds: number | null;
  isOpen: boolean;
  closedSeconds: number | null;
  /** RouterOS conntrack countdown until the router discards the entry; reset on every packet. */
  timeoutSeconds: number | null;
  /** Initiated from the internet through a port forward; the client is the local server. */
  isInbound: boolean;
}

export interface TrafficTimePointDto {
  timestamp: string;
  txBytesPerSec: number;
  rxBytesPerSec: number;
}

export interface TrafficTimelineSeriesDto {
  name: string;
  txBytes: number;
  rxBytes: number;
}

export interface TrafficTimelinePointDto {
  timestamp: string;
  series: TrafficTimelineSeriesDto[];
}

/** One slot of a client's activity timeline: total bytes per application in that slot. */
export interface ClientActivitySlotDto {
  start: string;
  applications: TrafficTimelineSeriesDto[];
}

export interface ClientActivityDto {
  slotMs: number;
  slots: ClientActivitySlotDto[];
}

export interface TrafficTimelineDto {
  points: TrafficTimelinePointDto[];
  seriesNames: string[];
  peakBytesPerSec: number;
  peakTime: string | null;
  /** Width of each point's bucket. */
  bucketSeconds: number;
}

export interface TopTalkerInfoDto {
  ip: string;
  hostname: string | null;
  icon: string;
  totalBytes: number;
}

export interface TopTalkerTimelineDto {
  points: TrafficTimelinePointDto[];
  talkers: TopTalkerInfoDto[];
  peakBytesPerSec: number;
  peakTime: string | null;
  /** Width of each point's bucket. */
  bucketSeconds: number;
}
