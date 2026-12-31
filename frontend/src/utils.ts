// The theme's download and upload colours (index.css); chart strokes, fills and gradient stops resolve
// them like any other CSS value, and they follow the light/dark theme.
export const DOWNLOAD_COLOR = 'var(--color-download)';
export const UPLOAD_COLOR = 'var(--color-upload)';

/** A theme colour as a literal value, for renderers outside CSS (WebGL). Read when called. */
export function themeColor(variable: string, fallback: string): string {
  const value = getComputedStyle(document.documentElement).getPropertyValue(variable).trim();
  return value || fallback;
}

/** The name of a traffic destination or visitor. One without a name and an address stands for the small ones the poller summed up. */
export function destinationLabel(d: { domain: string | null; ip: string | null; isInbound?: boolean }): string {
  return d.domain || d.ip || (d.isInbound ? 'Several visitors' : 'Several destinations');
}

/** Where our own clients connected to, and who connected to them. */
export function splitByDirection<T extends { isInbound?: boolean }>(list: readonly T[]): { destinations: T[]; visitors: T[] } {
  return { destinations: list.filter(d => !d.isInbound), visitors: list.filter(d => d.isInbound) };
}

/** "1 visitor", "2 visitors" */
export const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`;

export function formatBytes(bytes: number): string {
  if (bytes < 0.5) return '0 B';
  const k = 1024;
  const sizes = ['B', 'KB', 'MB', 'GB', 'TB'];
  const i = Math.min(sizes.length - 1, Math.max(0, Math.floor(Math.log(bytes) / Math.log(k))));
  return `${parseFloat((bytes / Math.pow(k, i)).toFixed(1))} ${sizes[i]}`;
}

export function formatBitsPerSec(bytesPerSec: number): string {
  const bits = bytesPerSec * 8;
  if (bits < 0.05) return '0 bps';
  const k = 1000;
  const sizes = ['bps', 'Kbps', 'Mbps', 'Gbps'];
  // Clamped: values below 1 bps (mid-animation) and above Gbps still get a unit
  const i = Math.min(sizes.length - 1, Math.max(0, Math.floor(Math.log(bits) / Math.log(k))));
  return `${parseFloat((bits / Math.pow(k, i)).toFixed(1))} ${sizes[i]}`;
}

/** Elapsed time in its two largest units: "45s", "5m 3s", "2h 5m", "3d 4h". Unknown or negative → "—". */
export function formatDuration(seconds: number | null | undefined): string {
  if (seconds === null || seconds === undefined || !Number.isFinite(seconds) || seconds < 0) return '—';
  const s = Math.floor(seconds);
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m ${s % 60}s`;
  if (s < 86400) return `${Math.floor(s / 3600)}h ${Math.floor((s % 3600) / 60)}m`;
  return `${Math.floor(s / 86400)}d ${Math.floor((s % 86400) / 3600)}h`;
}

/** Duration between two ISO timestamps (see {@link formatDuration}). */
export function formatDurationBetween(fromIso: string, toIso: string): string {
  return formatDuration((Date.parse(toIso) - Date.parse(fromIso)) / 1000);
}

/** Device uptime; 0 means "not reported". */
export function formatUptime(seconds: number | null | undefined): string {
  return seconds ? formatDuration(seconds) : '—';
}

/** "45s ago", "5m ago", "2h 5m ago", "3d 4h ago"; timestamps in the future (clock skew) read "just now". */
export function formatRelative(iso: string): string {
  const seconds = (Date.now() - Date.parse(iso)) / 1000;
  if (!Number.isFinite(seconds)) return '—';
  if (seconds < 0) return 'just now';
  const duration = formatDuration(seconds);
  // Minutes alone are precise enough under an hour
  return `${seconds >= 60 && seconds < 3600 ? `${Math.floor(seconds / 60)}m` : duration} ago`;
}

/**
 * Chart axis/tooltip time for a range: seconds up to 1 h, minutes up to 24 h, date + time beyond.
 * Without a range it always shows seconds.
 */
export function formatClock(t: number | string, rangeHours = 0): string {
  const d = new Date(t);
  if (rangeHours <= 1) return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
  if (rangeHours <= 24) return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  return d.toLocaleDateString([], { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
}

/** "14:32" today, "Mon 14:32" within a week, else "24 Dec 14:32". */
export function formatWhen(t: number | string, now = Date.now()): string {
  const d = new Date(t);
  const time = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  if (new Date(now).toDateString() === d.toDateString()) return time;
  const day: Intl.DateTimeFormatOptions = now - d.getTime() < 6 * 86_400_000 ? { weekday: 'short' } : { day: 'numeric', month: 'short' };
  return `${d.toLocaleDateString([], day)} ${time}`;
}

export function formatLatency(ms: number | null | undefined): string {
  if (ms === null || ms === undefined) return '—';
  if (ms < 1) return '<1 ms';
  return `${ms.toFixed(1)} ms`;
}

export function formatPercent(value: number | null | undefined): string {
  if (value === null || value === undefined) return '—';
  return `${value.toFixed(1)}%`;
}

/** Extract root domain for favicon lookup, handling edge cases like one.one.one.one */
export function extractRootDomain(domain: string): string {
  const parts = domain.toLowerCase().split('.');
  // If all parts are the same word (e.g. one.one.one.one), return as-is
  if (parts.length > 2 && new Set(parts).size === 1) return domain;
  // Standard: keep last two segments
  if (parts.length <= 2) return domain;
  return domain.replace(/^.*?\.(?=[^.]+\.[^.]+$)/, '');
}

/** Best-effort: extract a plausible .com domain from an ASN org name */
export function asnToFaviconDomain(asn: string): string | null {
  const cleaned = asn
    // "AS15169 Google LLC": the number isn't part of the name
    .replace(/^AS\d+\s+/i, '')
    // Whole words only: "Corporation" keeps no "oration", "Amazon.com" keeps its "com"
    .replace(/,?\s*\b(Incorporated|Inc|LLC|Ltd|Limited|GmbH|B\.?V|Corporation|Corp|Company|Co|S\.?A|AG|plc)\b\.?/gi, '')
    .replace(/[^a-zA-Z0-9. ]/g, '')
    .trim();
  if (!cleaned) return null;
  if (cleaned.includes('.')) {
    const dotPart = cleaned.split(/\s+/).find(p => p.includes('.'));
    if (dotPart) return dotPart.toLowerCase();
  }
  const firstWord = cleaned.split(/\s+/)[0];
  return firstWord ? `${firstWord.toLowerCase()}.com` : null;
}

/**
 * Build an ordered list of favicon domains to try:
 * 1. Full site domain (e.g. video.google.com)
 * 2. Base/root domain (e.g. google.com)
 * 3. ASN-derived domain (e.g. google.com from "Google LLC")
 * Returns a deduped, non-null array (may be empty).
 */
export function buildFaviconDomains(domain: string | null | undefined, asn: string | null | undefined): string[] {
  const list: string[] = [];
  if (domain) {
    list.push(domain);                        // 1. site favicon
    const root = extractRootDomain(domain);
    if (root !== domain) list.push(root);      // 2. base domain favicon
  }
  if (asn) {
    const asnDom = asnToFaviconDomain(asn);
    if (asnDom) list.push(asnDom);             // 3. ASN favicon
  }
  // Dedupe (case-insensitive) while preserving order
  return [...new Map(list.map(d => [d.toLowerCase(), d])).values()];
}

/**
 * Formats a traffic share percentage. Shares that are tiny but non-zero
 * (including ones the backend already rounded down to 0) show as "<0.1%"
 * instead of a misleading "0%".
 */
export function formatShare(pct: number, bytes?: number): string {
  if ((pct > 0 && pct < 0.1) || (pct === 0 && (bytes ?? 0) > 0)) return '<0.1%';
  return `${Number(pct.toFixed(1))}%`;
}

/** Table sort comparison: numbers numerically, anything else as text; `desc` reverses. */
export function compareSortValues(a: unknown, b: unknown, dir: 'asc' | 'desc'): number {
  const cmp = typeof a === 'number' && typeof b === 'number' ? a - b : String(a).localeCompare(String(b));
  return dir === 'asc' ? cmp : -cmp;
}

/** "14:05 – 14:10" label for a selected time window (epoch ms). */
export function formatWindow(w: { from: number; to: number }, rangeHours: number): string {
  return `${formatClock(w.from, rangeHours)} – ${formatClock(w.to, rangeHours)}`;
}
