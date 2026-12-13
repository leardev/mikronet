export interface CloudflareConfigDto {
  configured: boolean;
  accountId?: string;
  enabled?: boolean;
  createdAt?: string;
  /** Set while Cloudflare refuses lookups (quota, token, rate limit): when MikroNet tries again, and why */
  lookupsPausedUntil?: string | null;
  lookupsPausedReason?: string | null;
}

export interface CloudflareConfigUpsertDto {
  accountId: string;
  apiToken: string;
  enabled?: boolean;
}

export interface DomainCategoryDto {
  id: number;
  name: string;
  superCategoryId?: number;
}

export interface DomainIntelResultDto {
  domain: string;
  /** Content categories: what the site is about */
  categories: DomainCategoryDto[];
  /** Cloudflare security verdicts (Malware, Phishing, Command and Control…); empty for clean domains */
  riskTypes: DomainCategoryDto[];
  popularityRank?: number;
  riskScore?: number;
  application?: string;
}
