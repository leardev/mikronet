/** Which names a DNS view covers: internet names, names of the local network, or both. */
export type DnsScope = 'internet' | 'local' | 'all';

export interface DnsStatsDto {
  totalQueries: number;
  uniqueClients: number;
  uniqueDomains: number;
  queriesPerMinute: number;
}

export interface DnsTopDomainDto {
  domain: string;
  queryCount: number;
  clientCount: number;
  lastSeen: string;
}

export interface DnsTopClientDto {
  clientIp: string;
  queryCount: number;
  domainCount: number;
  lastSeen: string;
  /** Every address merged into this row (IPv4, IPv6, link-local), clientIp first. */
  addresses: string[];
}

export interface DnsQueryDto {
  id: number;
  timestamp: string;
  clientIp: string;
  domain: string;
  queryType: string;
}

export interface DnsDomainClientDto {
  clientIp: string;
  queryCount: number;
  lastSeen: string;
}

export interface DnsClientDomainDto {
  domain: string;
  queryCount: number;
  topQueryType: string;
  lastSeen: string;
}

/** What the traffic signatures say about a looked-up domain. */
export interface DnsDomainCategoryDto {
  application: string;
  /** Category key of domainCategories.ts */
  category: string;
}

export interface DnsDomainInfoDto {
  countryCode: string;
  countryName: string;
  asName: string;
  asDomain: string;
}
