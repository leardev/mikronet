/** The Settings page's tabs; the command palette also finds them by their keywords. */
export type SettingsTab = 'general' | 'modules' | 'traffic' | 'retention' | 'auth' | 'alerts' | 'audit';

export const SETTINGS_TABS: { id: SettingsTab; label: string; keywords: string }[] = [
  { id: 'general', label: 'General', keywords: 'instance name branding updates version release guided setup wizard first run shared addresses load balancer failover cluster virtual ip vip' },
  { id: 'modules', label: 'Modules', keywords: 'enable disable sections features' },
  { id: 'traffic', label: 'Traffic', keywords: 'classification dns enrichment local domains geoip ipinfo token map country asn' },
  { id: 'retention', label: 'Data Retention', keywords: 'storage history database purge delete' },
  { id: 'auth', label: 'Authentication', keywords: 'oidc login sso users passwords passkeys api keys tokens' },
  { id: 'alerts', label: 'Alerts', keywords: 'notifications rules email smtp telegram webhook maintenance thresholds latency ping targets' },
  { id: 'audit', label: 'Audit Log', keywords: 'who changed history' },
];
