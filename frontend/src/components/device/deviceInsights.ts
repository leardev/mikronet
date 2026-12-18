/* Pure helpers for the device pages: connection state, status vocabularies and formatting. */
import {
  mdiLock, mdiLockCheck, mdiLockOpenVariant, mdiShieldAlert, mdiLockAlert, mdiLockOpenVariantOutline, mdiLanConnect,
  mdiCheckCircle, mdiAlert, mdiAlertOctagon, mdiCircleOutline, mdiCancel, mdiHelpCircleOutline, mdiTimerSand,
} from '@mdi/js';
import type { BadgeVariant } from '../ui';
import type { DeviceDto, InsightTab, Issue, IssueArea, Severity } from '../../api';

export const isRouterOs = (deviceType: string) => deviceType === 'RouterOsRouter' || deviceType === 'RouterOsSwitch';

/* ---- Connection state ---- */
export type ConnectionState = 'tls_pinned' | 'tls_ca' | 'plaintext' | 'cert_changed' | 'tls_error' | 'http_only' | 'via_controller';

export function connectionState(d: Pick<DeviceDto, 'source' | 'deviceType' | 'lastErrorKind' | 'tlsPresentedFingerprint' | 'useTls' | 'tlsVerifyMode'>): ConnectionState {
  if (d.source === 'UniFi') return 'via_controller';
  if (!isRouterOs(d.deviceType)) return 'http_only';
  if (d.lastErrorKind === 'TlsCertificateChanged' || d.tlsPresentedFingerprint) return 'cert_changed';
  if (d.lastErrorKind?.startsWith('Tls')) return 'tls_error';
  if (!d.useTls) return 'plaintext';
  if (d.tlsVerifyMode === 'Ca') return 'tls_ca';
  return 'tls_pinned';
}

export const CONNECTION_META: Record<ConnectionState, { variant: BadgeVariant; icon: string; text: string; sort: number }> = {
  cert_changed: { variant: 'error', icon: mdiShieldAlert, text: 'Cert changed', sort: 0 },
  tls_error: { variant: 'error', icon: mdiLockAlert, text: 'TLS error', sort: 1 },
  plaintext: { variant: 'warning', icon: mdiLockOpenVariant, text: 'Unencrypted', sort: 2 },
  http_only: { variant: 'muted', icon: mdiLockOpenVariantOutline, text: 'HTTP only', sort: 3 },
  via_controller: { variant: 'muted', icon: mdiLanConnect, text: 'Via controller', sort: 4 },
  tls_pinned: { variant: 'success', icon: mdiLock, text: 'TLS · pinned', sort: 5 },
  tls_ca: { variant: 'success', icon: mdiLockCheck, text: 'TLS · CA', sort: 6 },
};

export function connectionTooltip(d: DeviceDto, state = connectionState(d)): string {
  switch (state) {
    case 'tls_pinned':
      return d.tlsFingerprint
        ? `Encrypted (API-SSL). Certificate pinned: ${shortFingerprint(d.tlsFingerprint)}`
        : 'Encrypted (API-SSL). The certificate is pinned on the first connection.';
    case 'tls_ca': return 'Encrypted (API-SSL). Verified against your CA certificate';
    case 'plaintext': return 'Plain API: password and data are sent unencrypted';
    case 'cert_changed': return 'Certificate changed. Polling stopped until an admin reviews it';
    case 'tls_error': return errorCopy(d.lastErrorKind, d).title;
    case 'http_only': return 'SwitchOS/TP-Link only offer an unencrypted web interface';
    case 'via_controller': return 'Read through the UniFi controller';
  }
}

/* ---- Fingerprints ---- */
/** "AB:CD:…" (uppercase colon pairs) from lowercase hex. */
export function formatFingerprint(hex: string): string {
  return (hex.replace(/[^0-9a-f]/gi, '').toUpperCase().match(/.{1,2}/g) ?? []).join(':');
}

export function shortFingerprint(hex: string): string {
  const f = formatFingerprint(hex);
  return f.length > 20 ? `${f.slice(0, 11)}…${f.slice(-5)}` : f;
}

/* ---- Item / severity states ---- */
export type UiState = 'normal' | 'warning' | 'critical' | 'info' | 'disabled' | 'unknown' | 'waiting';

export const STATE_META: Record<UiState, { variant: BadgeVariant; icon: string; text: string }> = {
  normal: { variant: 'success', icon: mdiCheckCircle, text: 'Normal' },
  warning: { variant: 'warning', icon: mdiAlert, text: 'Warning' },
  critical: { variant: 'error', icon: mdiAlertOctagon, text: 'Critical' },
  info: { variant: 'muted', icon: mdiCircleOutline, text: 'Idle' },
  disabled: { variant: 'muted', icon: mdiCancel, text: 'Disabled' },
  unknown: { variant: 'muted', icon: mdiHelpCircleOutline, text: 'Unknown' },
  waiting: { variant: 'muted', icon: mdiTimerSand, text: 'Waiting' },
};

export const SEVERITY_RANK: Record<string, number> = { critical: 0, warning: 1, unknown: 2, waiting: 3, ok: 4, na: 5 };

/** The fleet list "Issues" cell. */
export type IssuesCell = 'critical' | 'warning' | 'ok' | 'unknown' | 'waiting' | 'na';

export function issuesCell(d: DeviceDto): IssuesCell {
  if (d.insightsState === 'unsupported' || !isRouterOs(d.deviceType)) return 'na';
  if (d.insightsState === 'stale') return 'unknown';
  if (d.insightsState === 'waiting') return 'waiting';
  return d.issues.worst ?? 'ok';
}

export const ISSUES_CELL_META: Record<IssuesCell, { variant: BadgeVariant; icon: string; text: string }> = {
  critical: { variant: 'error', icon: mdiAlertOctagon, text: 'Critical' },
  warning: { variant: 'warning', icon: mdiAlert, text: 'Warning' },
  ok: { variant: 'success', icon: mdiCheckCircle, text: 'OK' },
  unknown: { variant: 'muted', icon: mdiHelpCircleOutline, text: 'Unknown' },
  waiting: { variant: 'muted', icon: mdiTimerSand, text: 'Waiting' },
  na: { variant: 'muted', icon: mdiCircleOutline, text: 'N/A' },
};

export const AREA_LABEL: Record<IssueArea, string> = {
  hardware: 'Hardware',
  poe: 'Ports',
  optics: 'Ports',
  port_errors: 'Ports',
  link_flap: 'Ports',
  link_speed: 'Ports',
  vpn: 'VPN',
  routing: 'Routing',
  ip_conflict: 'Network',
  dhcp: 'Network',
};

/** Dashboard chip category of an issue area. */
export const AREA_CATEGORY: Record<IssueArea, 'Hardware' | 'Ports' | 'VPN' | 'Routing' | 'Network'> = {
  hardware: 'Hardware', poe: 'Ports', optics: 'Ports', port_errors: 'Ports', link_flap: 'Ports', link_speed: 'Ports', vpn: 'VPN', routing: 'Routing',
  ip_conflict: 'Network', dhcp: 'Network',
};

/** Network issues (duplicate IP, unknown DHCP server) are listed on the router's overview. */
export const TAB_OF_AREA: Record<IssueArea, InsightTab | 'overview'> = {
  hardware: 'health', poe: 'ports', optics: 'ports', port_errors: 'ports', link_flap: 'ports', link_speed: 'ports', vpn: 'vpn', routing: 'routing',
  ip_conflict: 'overview', dhcp: 'overview',
};

export function severityText(s: Severity): string {
  return s === 'critical' ? 'Critical' : 'Warning';
}

/** `/devices/:id?tab=…&port=…` for an issue. */
export function issueLink(deviceId: string, tab: string, itemParam: string | null): string {
  return `/devices/${deviceId}?tab=${tab}${itemParam ? `&${itemParam}` : ''}`;
}

/**
 * Where an issue row leads: a duplicate IP address to the clients using it, anything else to its
 * device tab. `null` on the device page for issues shown on the tab that is open (`onTab`).
 */
type IssueRef = Pick<Issue, 'deviceId' | 'area' | 'item' | 'tab' | 'itemParam'>;
export function issueTarget(i: IssueRef): { to: string; label: string };
export function issueTarget(i: IssueRef, onTab: string): { to: string; label: string } | null;
export function issueTarget(i: IssueRef, onTab?: string): { to: string; label: string } | null {
  if (i.area === 'ip_conflict' && i.item !== 'more') return { to: `/clients?q=${encodeURIComponent(i.item)}`, label: 'Show clients' };
  if (onTab !== undefined && i.tab === onTab) return null;
  return { to: issueLink(i.deviceId, i.tab, i.itemParam), label: 'Open' };
}

/*
 * Chart series colours for sensors, optics and error counters. They avoid red/amber, which mark
 * thresholds, and the download blue / upload purple, which mean traffic direction everywhere else.
 */
export const SERIES_COLORS = ['#2dd4bf', '#f472b6', '#a3e635', '#94a3b8', 'var(--color-info)'];

/* ---- Formatting ---- */
/** "45 s", "12 min", "3 h", "2 d" (single unit, for ages). */
export function shortAge(seconds: number | null | undefined): string {
  if (seconds == null || !Number.isFinite(seconds) || seconds < 0) return '—';
  const s = Math.floor(seconds);
  if (s < 60) return `${s} s`;
  if (s < 3600) return `${Math.floor(s / 60)} min`;
  if (s < 86400) return `${Math.floor(s / 3600)} h`;
  return `${Math.floor(s / 86400)} d`;
}

export function secondsSince(iso: string | null | undefined): number | null {
  if (!iso) return null;
  const t = Date.parse(iso);
  return Number.isFinite(t) ? (Date.now() - t) / 1000 : null;
}

/** bit/s → "46.1 Mbps" */
export function formatBps(bps: number | null | undefined): string {
  if (bps == null || !Number.isFinite(bps)) return '—';
  if (bps < 1) return '0 bps';
  const units = ['bps', 'Kbps', 'Mbps', 'Gbps', 'Tbps'];
  const i = Math.min(units.length - 1, Math.floor(Math.log10(bps) / 3));
  return `${parseFloat((bps / 1000 ** i).toFixed(1))} ${units[i]}`;
}

/** bit/s → compact "46.1M" (queue limits, rates in tight cells) */
export function formatBitsShort(bps: number | null | undefined): string {
  if (bps == null || !Number.isFinite(bps)) return '—';
  if (bps < 1000) return `${Math.round(bps)}`;
  const units = ['', 'k', 'M', 'G', 'T'];
  const i = Math.min(units.length - 1, Math.floor(Math.log10(bps) / 3));
  return `${parseFloat((bps / 1000 ** i).toFixed(1))}${units[i]}`;
}

export function formatCount(n: number | null | undefined): string {
  if (n == null) return '—';
  return n.toLocaleString();
}

export function formatDateTime(iso: string | null | undefined): string {
  if (!iso) return '—';
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleString([], { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
}

export function formatDate(iso: string | null | undefined): string {
  if (!iso) return '—';
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleDateString([], { day: 'numeric', month: 'short', year: 'numeric' });
}

/** "1G", "100M", "10G" from RouterOS rates ("1Gbps", "100Mbps"). */
export function shortRate(rate: string | null | undefined): string {
  if (!rate) return '—';
  return rate.replace(/bps$/i, '').replace(/^(\d+(?:\.\d+)?)([KMG])$/i, '$1$2');
}

export function sensorValue(value: number | null, text: string | null, unit: string): string {
  if (value == null) return text ? text.toUpperCase() === 'OK' ? 'OK' : text.charAt(0).toUpperCase() + text.slice(1) : '—';
  if (unit === 'C') return `${Math.round(value)} °C`;
  if (unit === 'RPM') return `${Math.round(value).toLocaleString()} rpm`;
  if (unit === 'V') return `${value.toFixed(value < 10 ? 2 : 1)} V`;
  return `${parseFloat(value.toFixed(1))}${unit ? ` ${unit}` : ''}`;
}

/** Natural port order: ether1, ether2 … ether10, sfp… */
export function naturalCompare(a: string, b: string): number {
  return a.localeCompare(b, undefined, { numeric: true, sensitivity: 'base' });
}

/* ---- Connection error copy (§3.6) ---- */
export interface ErrorCopy { title: string; body: string; action?: 'prepare' | 'review' | 'edit' | 'port8729' | 'switchTls' }

export function errorCopy(kindOrCode: string | null | undefined, ctx: { host?: string; port?: number; useTls?: boolean } = {}): ErrorCopy {
  const host = ctx.host ?? 'the router';
  const port = ctx.port ?? '';
  switch (kindOrCode) {
    case 'TlsNoCertificate': case 'tls_no_certificate':
      return { title: 'TLS handshake failed: API-SSL probably has no certificate', body: 'RouterOS turns on API-SSL without a certificate and then offers only anonymous encryption, which MikroNet refuses because it can\'t be verified. Create a certificate on the router and assign it to API-SSL.', action: 'prepare' };
    case 'TlsHandshakeFailed': case 'tls_handshake_failed':
      return { title: 'TLS handshake failed', body: 'The router and MikroNet couldn\'t agree on a secure connection. Make sure API-SSL uses a certificate with an RSA or ECDSA key and allows TLS 1.2 or newer.', action: 'prepare' };
    case 'TlsCertificateChanged': case 'cert_mismatch':
      return { title: 'Certificate changed', body: 'The router presented a different certificate than the pinned one. Polling is stopped until an administrator reviews it.', action: 'review' };
    case 'TlsCaUntrusted': case 'ca_untrusted':
      return { title: 'Certificate not signed by your CA', body: 'The router\'s certificate isn\'t signed by the CA certificate you provided.', action: 'edit' };
    case 'TlsHostnameMismatch': case 'hostname_mismatch':
      return { title: `Certificate doesn't match ${host}`, body: `Use one of the names the certificate is issued for as Host, or reissue the certificate with ${host} in its subject alternative names.`, action: 'edit' };
    case 'TlsCertExpired': case 'cert_expired':
      return { title: 'Certificate expired', body: 'The router\'s certificate has expired.', action: 'edit' };
    case 'TlsNotTls': case 'not_tls':
      return { title: 'The router didn\'t answer with TLS', body: `Port ${port} looks like the unencrypted API. API-SSL usually runs on 8729.`, action: 'port8729' };
    case 'tls_on_plain':
      return { title: 'The router expects TLS on this port', body: `Port ${port} answered with TLS. Switch Encryption to "Encrypted (API-SSL)".`, action: 'switchTls' };
    case 'Unreachable': case 'connection_refused':
      return { title: 'Connection refused', body: `Nothing is listening on ${host}:${port}. Check that the ${ctx.useTls ? 'api-ssl' : 'api'} service is enabled under IP → Services.` };
    case 'Timeout': case 'timeout':
      return { title: `No answer from ${host}:${port}`, body: 'The router didn\'t respond within 10 seconds. Check the address, firewall rules and the service\'s "Available from" list.' };
    case 'AuthFailed': case 'auth_failed':
      return { title: 'Login failed', body: 'RouterOS rejected the username or password.' };
    case 'PermissionDenied': case 'permission_denied':
      return { title: 'Missing permission', body: 'The user\'s group needs the "api" and "read" policies (and "test" for client liveness checks).', action: 'prepare' };
    case 'dns_failed':
      return { title: `Can't resolve ${host}`, body: 'Check the host name or use the IP address.' };
    default:
      return { title: 'Couldn\'t connect', body: '' };
  }
}

/* ---- Clipboard ---- */
/**
 * Copies text. The Clipboard API needs a secure context (HTTPS or localhost), which plain-HTTP LAN installs
 * lack, so this falls back to a hidden textarea. Resolves false when nothing worked.
 */
export async function copyText(text: string): Promise<boolean> {
  try {
    if (window.isSecureContext && navigator.clipboard) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch { /* fall back */ }
  const ta = document.createElement('textarea');
  ta.value = text;
  ta.setAttribute('readonly', '');
  ta.style.position = 'fixed';
  ta.style.opacity = '0';
  document.body.appendChild(ta);
  ta.select();
  let ok: boolean;
  try { ok = document.execCommand('copy'); } catch { ok = false; }
  document.body.removeChild(ta);
  return ok;
}
