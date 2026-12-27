/* eslint-disable react-refresh/only-export-components */
/**
 * Application/protocol brand icons for the traffic page.
 * Services with a known domain use real favicons via the backend proxy.
 * Protocol-level entries (SSH, DNS, ICMP, etc.) use lucide-react icons.
 *
 * All app name → domain and vendor keyword → domain mappings live in
 * backend-rs/data/app-signatures.json and are resolved via the unified
 * GET /api/v1/icons/resolve/{name} endpoint.
 */
import { useState, useEffect, useMemo } from 'react';
import {
  mdiEarth, mdiLock, mdiShieldOutline, mdiEmail, mdiConsole, mdiMessageText,
  mdiVideo, mdiRadio, mdiServer, mdiWifi, mdiCellphone, mdiHarddisk,
  mdiClock, mdiDotsHorizontal, mdiEye, mdiLan, mdiServerNetwork,
} from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import { asnToFaviconDomain, buildFaviconDomains } from '../utils';
import { useIcon, loadIcon, iconUrl, resolveIconUrl } from './iconLoader';
import type { ReactNode } from 'react';

/* ------------------------------------------------------------------ */
/*  Vendor initials placeholder (dark-theme styled)                   */
/* ------------------------------------------------------------------ */
const PLACEHOLDER_COLORS = [
  '#3b82f6', '#6366f1', '#8b5cf6', '#a855f7', '#d946ef',
  '#ec4899', '#f43f5e', '#ef4444', '#f97316', '#eab308',
  '#22c55e', '#14b8a6', '#06b6d4', '#0ea5e9', '#6b7280',
];

function hashCode(s: string): number {
  let h = 0;
  for (let i = 0; i < s.length; i++) h = ((h << 5) - h + s.charCodeAt(i)) | 0;
  return Math.abs(h);
}

function getInitials(vendor: string): string {
  const words = vendor.replace(/[,.()[\]]/g, ' ').trim().split(/\s+/).filter(w => w.length > 1);
  if (words.length === 0) return '?';
  if (words.length === 1) return words[0].substring(0, 2).toUpperCase();
  return (words[0][0] + words[1][0]).toUpperCase();
}

function VendorPlaceholder({ vendor, size = 14 }: { vendor: string; size?: number }) {
  const color = PLACEHOLDER_COLORS[hashCode(vendor) % PLACEHOLDER_COLORS.length];
  const initials = getInitials(vendor);
  return (
    <span
      style={{
        display: 'inline-flex',
        alignItems: 'center',
        justifyContent: 'center',
        width: size,
        height: size,
        borderRadius: 3,
        backgroundColor: color + '30',
        color,
        fontSize: size * 0.5,
        fontWeight: 700,
        lineHeight: 1,
        flexShrink: 0,
        letterSpacing: '-0.5px',
      }}
      title={vendor}
    >
      {initials}
    </span>
  );
}

/* ------------------------------------------------------------------ */
/*  VendorIcon — uses unified /api/v1/icons/resolve/{name} endpoint   */
/*  Backend handles: iconDomains → vendorDomains → guess → DDG lookup */
/*  Falls back to initials placeholder on error/404                   */
/* ------------------------------------------------------------------ */
export function VendorIcon({ vendor, size = 14 }: { vendor: string | null; size?: number }) {
  const icon = useIcon(vendor ? resolveIconUrl(vendor) : null);
  if (!vendor) return null;
  // Initials stand in while loading too, so rows don't reflow when the logo arrives
  if (icon.status !== 'ok') return <VendorPlaceholder vendor={vendor} size={size} />;
  return <img src={icon.src} alt="" width={size} height={size} style={{ borderRadius: 3, flexShrink: 0 }} />;
}

/* ------------------------------------------------------------------ */
/*  Protocol-level icons (lucide) — these have no website favicon     */
/* ------------------------------------------------------------------ */
interface ProtocolIconEntry { icon: ReactNode; color: string }
const SIZE = 16;

const PROTOCOL_ICONS: Record<string, ProtocolIconEntry> = {
  // Sums, not applications: no site to take an icon from
  'Other': { icon: <MdiIcon path={mdiDotsHorizontal} size={SIZE} />, color: '#9aa3b2' },
  'Other applications': { icon: <MdiIcon path={mdiDotsHorizontal} size={SIZE} />, color: '#9aa3b2' },
  'Other connections': { icon: <MdiIcon path={mdiDotsHorizontal} size={SIZE} />, color: '#9aa3b2' },
  'TCP': { icon: <MdiIcon path={mdiLock} size={SIZE} />, color: '#9aa3b2' },
  'UDP': { icon: <MdiIcon path={mdiRadio} size={SIZE} />, color: '#9aa3b2' },
  'HTTPS': { icon: <MdiIcon path={mdiLock} size={SIZE} />, color: '#00b373' },
  'HTTPS (Alt)': { icon: <MdiIcon path={mdiLock} size={SIZE} />, color: '#00b373' },
  'HTTP': { icon: <MdiIcon path={mdiEarth} size={SIZE} />, color: '#4da6ff' },
  'DNS': { icon: <MdiIcon path={mdiServer} size={SIZE} />, color: '#f5a623' },
  'DNS over TLS': { icon: <MdiIcon path={mdiShieldOutline} size={SIZE} />, color: '#f5a623' },
  'DNS over QUIC': { icon: <MdiIcon path={mdiShieldOutline} size={SIZE} />, color: '#f5a623' },
  'mDNS': { icon: <MdiIcon path={mdiWifi} size={SIZE} />, color: '#f5a623' },
  'Email (SMTP)': { icon: <MdiIcon path={mdiEmail} size={SIZE} />, color: '#4da6ff' },
  'Email (POP3)': { icon: <MdiIcon path={mdiEmail} size={SIZE} />, color: '#4da6ff' },
  'Email (IMAP)': { icon: <MdiIcon path={mdiEmail} size={SIZE} />, color: '#4da6ff' },
  'SSH': { icon: <MdiIcon path={mdiConsole} size={SIZE} />, color: '#9aa3b2' },
  'Telnet': { icon: <MdiIcon path={mdiConsole} size={SIZE} />, color: '#6b7280' },
  'RDP': { icon: <MdiIcon path={mdiCellphone} size={SIZE} />, color: '#006fff' },
  'VNC': { icon: <MdiIcon path={mdiCellphone} size={SIZE} />, color: '#006fff' },
  'OpenVPN': { icon: <MdiIcon path={mdiShieldOutline} size={SIZE} />, color: '#f5a623' },
  'IPSec VPN': { icon: <MdiIcon path={mdiShieldOutline} size={SIZE} />, color: '#f5a623' },
  'L2TP VPN': { icon: <MdiIcon path={mdiShieldOutline} size={SIZE} />, color: '#f5a623' },
  'PPTP VPN': { icon: <MdiIcon path={mdiShieldOutline} size={SIZE} />, color: '#f5a623' },
  'GRE / VPN': { icon: <MdiIcon path={mdiShieldOutline} size={SIZE} />, color: '#f5a623' },
  'ICMP': { icon: <MdiIcon path={mdiLan} size={SIZE} />, color: '#9aa3b2' },
  'OSPF': { icon: <MdiIcon path={mdiLan} size={SIZE} />, color: '#9aa3b2' },
  'IGMP': { icon: <MdiIcon path={mdiLan} size={SIZE} />, color: '#9aa3b2' },
  'NTP': { icon: <MdiIcon path={mdiClock} size={SIZE} />, color: '#9aa3b2' },
  'SNMP': { icon: <MdiIcon path={mdiEye} size={SIZE} />, color: '#9aa3b2' },
  'Syslog': { icon: <MdiIcon path={mdiServer} size={SIZE} />, color: '#9aa3b2' },
  'DHCP': { icon: <MdiIcon path={mdiWifi} size={SIZE} />, color: '#00b4d8' },
  'DHCPv6': { icon: <MdiIcon path={mdiWifi} size={SIZE} />, color: '#00b4d8' },
  'FTP': { icon: <MdiIcon path={mdiHarddisk} size={SIZE} />, color: '#9aa3b2' },
  'TFTP': { icon: <MdiIcon path={mdiHarddisk} size={SIZE} />, color: '#9aa3b2' },
  'SFTP': { icon: <MdiIcon path={mdiHarddisk} size={SIZE} />, color: '#9aa3b2' },
  'rsync': { icon: <MdiIcon path={mdiHarddisk} size={SIZE} />, color: '#9aa3b2' },
  'NFS': { icon: <MdiIcon path={mdiHarddisk} size={SIZE} />, color: '#c084fc' },
  'SMB / CIFS': { icon: <MdiIcon path={mdiHarddisk} size={SIZE} />, color: '#4da6ff' },
  'NetBIOS / SMB': { icon: <MdiIcon path={mdiHarddisk} size={SIZE} />, color: '#4da6ff' },
  'LLMNR': { icon: <MdiIcon path={mdiServer} size={SIZE} />, color: '#f5a623' },
  'HTTP Proxy': { icon: <MdiIcon path={mdiEarth} size={SIZE} />, color: '#4da6ff' },
  'QUIC / HTTP3': { icon: <MdiIcon path={mdiLock} size={SIZE} />, color: '#00b373' },
  'MySQL': { icon: <MdiIcon path={mdiServer} size={SIZE} />, color: '#00a4c9' },
  'PostgreSQL': { icon: <MdiIcon path={mdiServer} size={SIZE} />, color: '#5b9bd5' },
  'MSSQL': { icon: <MdiIcon path={mdiServer} size={SIZE} />, color: '#cc2927' },
  'MongoDB': { icon: <MdiIcon path={mdiServer} size={SIZE} />, color: '#47a248' },
  'Redis': { icon: <MdiIcon path={mdiServer} size={SIZE} />, color: '#dc382d' },
  'AMQP / RabbitMQ': { icon: <MdiIcon path={mdiServer} size={SIZE} />, color: '#ff6600' },
  'Kafka': { icon: <MdiIcon path={mdiServer} size={SIZE} />, color: '#9aa3b2' },
  'MQTT': { icon: <MdiIcon path={mdiWifi} size={SIZE} />, color: '#c084fc' },
  'iSCSI': { icon: <MdiIcon path={mdiHarddisk} size={SIZE} />, color: '#c084fc' },
  'LDAP': { icon: <MdiIcon path={mdiShieldOutline} size={SIZE} />, color: '#9aa3b2' },
  'Kerberos': { icon: <MdiIcon path={mdiShieldOutline} size={SIZE} />, color: '#9aa3b2' },
  'SIP (VoIP)': { icon: <MdiIcon path={mdiMessageText} size={SIZE} />, color: '#00b4d8' },
  'RTP (VoIP)': { icon: <MdiIcon path={mdiMessageText} size={SIZE} />, color: '#00b4d8' },
  'STUN / TURN': { icon: <MdiIcon path={mdiLan} size={SIZE} />, color: '#9aa3b2' },
  'BGP': { icon: <MdiIcon path={mdiLan} size={SIZE} />, color: '#9aa3b2' },
  'RIP': { icon: <MdiIcon path={mdiLan} size={SIZE} />, color: '#9aa3b2' },
  'Kubernetes API': { icon: <MdiIcon path={mdiServer} size={SIZE} />, color: '#326ce5' },
  'Prometheus': { icon: <MdiIcon path={mdiEye} size={SIZE} />, color: '#e6522c' },
  'Grafana': { icon: <MdiIcon path={mdiEye} size={SIZE} />, color: '#f46800' },
  'IPP (Printing)': { icon: <MdiIcon path={mdiServer} size={SIZE} />, color: '#9aa3b2' },
  'RTMP (Streaming)': { icon: <MdiIcon path={mdiVideo} size={SIZE} />, color: '#f03d3d' },
  'RTSP (Streaming)': { icon: <MdiIcon path={mdiVideo} size={SIZE} />, color: '#f03d3d' },
  'TeamSpeak (Voice)': { icon: <MdiIcon path={mdiMessageText} size={SIZE} />, color: '#2580c3' },
  'Mumble': { icon: <MdiIcon path={mdiMessageText} size={SIZE} />, color: '#9aa3b2' },
  'XMPP / Game Chat': { icon: <MdiIcon path={mdiMessageText} size={SIZE} />, color: '#9aa3b2' },
};

/* Brand colors for chart fills (used by getAppColor) */
const APP_COLORS: Record<string, string> = {
  'Netflix': '#e50914', 'YouTube': '#ff0000',
  'Twitch': '#9146ff', 'Spotify': '#1db954', 'Disney+': '#113ccf',
  'Facebook': '#1877f2', 'Facebook / Meta': '#1877f2', 'Instagram': '#e4405f',
  'WhatsApp': '#25d366', 'X / Twitter': '#1da1f2', 'TikTok': '#ff0050',
  'Snapchat': '#fffc00', 'Reddit': '#ff4500', 'LinkedIn': '#0a66c2',
  'Pinterest': '#e60023', 'Telegram': '#229ed9', 'Signal': '#3a76f0',
  'Discord': '#5865f2', 'Slack': '#4a154b', 'Threads': '#ffffff',
  'Zoom': '#2d8cff', 'Microsoft Teams': '#6264a7', 'Webex': '#00bceb',
  'Google': '#4285f4', 'Google Drive': '#0f9d58', 'Google Maps': '#34a853',
  'Google Play': '#48ff48', 'Gmail': '#ea4335',
  'Microsoft / Azure': '#0078d4', 'Microsoft 365': '#d83b01',
  'Amazon / AWS': '#ff9900', 'Amazon': '#ff9900',
  'Apple': '#a2aaad', 'Apple Updates': '#a2aaad',
  'Cloudflare': '#f48120', 'Akamai CDN': '#009bdb',
  'Hetzner': '#d50c2d', 'DigitalOcean': '#0080ff',
  'Steam': '#66c0f4', 'Battle.net': '#00aeff', 'Epic Games': '#8a8a8a',
  'GitHub': '#f0f0f0', 'GitLab': '#fc6d26',
  'OpenAI / ChatGPT': '#10a37f', 'Anthropic / Claude': '#d4a27f',
  'PayPal': '#003087', 'Stripe': '#635bff',
};

/* ------------------------------------------------------------------ */
/*  FaviconImg — cached <img> with cascading domain fallback          */
/*  Shows globe icon immediately, swaps to real favicon once loaded.   */
/*  Tries: domain → each fallbackDomains entry → globe icon           */
/* ------------------------------------------------------------------ */

export function FaviconImg({ domain, fallbackDomain, fallbackDomains, size = 16, className }: { domain: string; fallbackDomain?: string; fallbackDomains?: string[]; size?: number; className?: string }) {
  // Build ordered list of unique domains to try. Keyed on the contents, not the array: callers
  // pass a fresh fallbackDomains array every render, which would otherwise restart the cascade
  // on each poll.
  const key = [domain, ...(fallbackDomains ?? (fallbackDomain ? [fallbackDomain] : []))].join('\n');
  const domains = useMemo(
    () => [...new Map(key.split('\n').map(d => [d.toLowerCase(), d])).values()],
    [key],
  );

  // Which candidate is being tried; reset when the candidate list itself changes
  const [attempt, setAttempt] = useState({ domains, level: 0 });
  let level = attempt.level;
  if (attempt.domains !== domains) {
    level = 0;
    setAttempt({ domains, level });
  }

  const currentDomain = level < domains.length ? domains[level] : null;
  const icon = useIcon(currentDomain ? iconUrl(currentDomain) : null);

  // This candidate has no icon — move on to the next one (globe once all are exhausted)
  if (icon.status === 'missing' && currentDomain) setAttempt({ domains, level: level + 1 });

  return (
    <span style={{ display: 'inline-flex', width: size, height: size, flexShrink: 0 }} className={className}>
      {icon.status === 'ok'
        ? <img src={icon.src} alt="" width={size} height={size} style={{ borderRadius: 3 }} />
        : <MdiIcon path={mdiEarth} size={size} style={{ color: '#9aa3b2' }} />}
    </span>
  );
}

/* ------------------------------------------------------------------ */
/*  DestinationIcon — the icon for a remote destination: its site's   */
/*  favicon, then its base domain's, then the AS organisation's, then */
/*  a globe. Use this wherever a domain/IP destination is listed.     */
/* ------------------------------------------------------------------ */
export function DestinationIcon({ domain, asn, asDomain, size = 16, className }: {
  domain?: string | null;
  /** AS organisation name, e.g. "Cloudflare, Inc." */
  asn?: string | null;
  /** Exact AS domain when known (GeoIP data) */
  asDomain?: string | null;
  size?: number;
  className?: string;
}) {
  const domains = buildFaviconDomains(domain, asn);
  if (asDomain && !domains.some(d => d.toLowerCase() === asDomain.toLowerCase())) domains.push(asDomain);
  if (domains.length === 0) return null;
  return <FaviconImg domain={domains[0]} fallbackDomains={domains.slice(1)} size={size} className={className} />;
}

/* ------------------------------------------------------------------ */
/*  AsnIcon — favicon for the network/organization behind an ASN      */
/*  Prefers the exact AS domain (from GeoIP data); falls back to a    */
/*  best-effort domain guessed from the AS org name; shows a server-  */
/*  network glyph when neither yields a usable domain.                */
/* ------------------------------------------------------------------ */
export function AsnIcon({ asName, asDomain, size = 14, className }: { asName?: string | null; asDomain?: string | null; size?: number; className?: string }) {
  const domains = useMemo(() => {
    const list: string[] = [];
    if (asDomain) list.push(asDomain);
    if (asName) {
      const guess = asnToFaviconDomain(asName);
      if (guess) list.push(guess);
    }
    return [...new Map(list.map(d => [d.toLowerCase(), d])).values()];
  }, [asName, asDomain]);

  if (domains.length === 0) {
    return <MdiIcon path={mdiServerNetwork} size={size} className={className} style={{ color: '#9aa3b2' }} />;
  }
  return <FaviconImg domain={domains[0]} fallbackDomains={domains.slice(1)} size={size} className={className} />;
}

/* ------------------------------------------------------------------ */
/*  ResolveIcon — uses unified /api/v1/icons/resolve/{name}           */
/*  Falls back to a provided fallback element on error/404            */
/* ------------------------------------------------------------------ */
function ResolveIcon({ name, size = 16, fallback }: { name: string; size?: number; fallback: ReactNode }) {
  const icon = useIcon(resolveIconUrl(name));
  // The fallback glyph doubles as the loading state, so nothing pops in or shifts
  if (icon.status !== 'ok') return <>{fallback}</>;
  return <img src={icon.src} alt="" width={size} height={size} style={{ borderRadius: 3, flexShrink: 0 }} />;
}

/* ------------------------------------------------------------------ */
/*  AppIcon — primary export, renders favicon or lucide icon          */
/* ------------------------------------------------------------------ */
/** True if `name` renders as a built-in protocol icon (no favicon lookup) */
export function isProtocolIcon(name: string): boolean {
  return name in PROTOCOL_ICONS;
}

export function AppIcon({ name, size: iconSize = 16 }: { name: string; size?: number }) {
  // 1. Try protocol icon (instant, no network request)
  const proto = PROTOCOL_ICONS[name];
  if (proto) return <span style={{ color: proto.color, display: 'inline-flex' }}>{proto.icon}</span>;

  // 2. Try unified resolve endpoint (iconDomains → vendorDomains → DDG)
  return (
    <ResolveIcon
      name={name}
      size={iconSize}
      fallback={<MdiIcon path={mdiEarth} size={iconSize} style={{ color: '#9aa3b2' }} />}
    />
  );
}

/* ------------------------------------------------------------------ */
/*  Favicon dominant color extraction                                  */
/*  Loads favicon into an offscreen canvas, samples pixels, finds the  */
/*  most frequent saturated color. Cache is global & persistent.       */
/* ------------------------------------------------------------------ */
const faviconColorCache = new Map<string, string>();
const pendingNames = new Set<string>();
const FALLBACK_COLOR = '#9aa3b2';

function extractDominantFromPixels(data: Uint8ClampedArray): string {
  const counts = new Map<string, { count: number; rSum: number; gSum: number; bSum: number }>();

  for (let i = 0; i < data.length; i += 4) {
    const r = data[i], g = data[i + 1], b = data[i + 2], a = data[i + 3];
    if (a < 128) continue; // skip transparent

    // Skip near-white / near-black
    const max = Math.max(r, g, b), min = Math.min(r, g, b);
    const lightness = (max + min) / 2;
    if (lightness > 235 || lightness < 20) continue;

    // Skip low-saturation (grays)
    const sat = max === 0 ? 0 : (max - min) / max;
    if (sat < 0.15) continue;

    // Quantize to reduce noise (8 levels per channel → 512 buckets)
    const qr = Math.round(r / 32) * 32;
    const qg = Math.round(g / 32) * 32;
    const qb = Math.round(b / 32) * 32;
    const key = `${qr},${qg},${qb}`;

    const entry = counts.get(key);
    if (entry) {
      entry.count++;
      entry.rSum += r;
      entry.gSum += g;
      entry.bSum += b;
    } else {
      counts.set(key, { count: 1, rSum: r, gSum: g, bSum: b });
    }
  }

  if (counts.size === 0) return FALLBACK_COLOR;

  // Find most frequent color bucket
  let best = { count: 0, rSum: 0, gSum: 0, bSum: 0 };
  for (const entry of counts.values()) {
    if (entry.count > best.count) best = entry;
  }

  // Average actual colors within the winning bucket
  let r = Math.round(best.rSum / best.count);
  let g = Math.round(best.gSum / best.count);
  let b = Math.round(best.bSum / best.count);

  // Ensure minimum brightness for dark-background visibility
  const brightness = (r * 299 + g * 587 + b * 114) / 1000;
  if (brightness < 90) {
    const factor = 90 / Math.max(brightness, 1);
    r = Math.min(255, Math.round(r * factor));
    g = Math.min(255, Math.round(g * factor));
    b = Math.min(255, Math.round(b * factor));
  }

  return '#' + [r, g, b].map(c => c.toString(16).padStart(2, '0')).join('');
}

async function loadImageAndExtract(url: string): Promise<string> {
  // Through the shared icon queue: colour extraction must not crowd out data requests either
  const src = await loadIcon(url);
  if (!src) return FALLBACK_COLOR;
  return new Promise(resolve => {
    const img = new Image();
    img.onload = () => {
      try {
        const canvas = document.createElement('canvas');
        const size = 32;
        canvas.width = size;
        canvas.height = size;
        const ctx = canvas.getContext('2d');
        if (!ctx) { resolve(FALLBACK_COLOR); return; }
        ctx.drawImage(img, 0, 0, size, size);
        const pixels = ctx.getImageData(0, 0, size, size).data;
        resolve(extractDominantFromPixels(pixels));
      } catch {
        resolve(FALLBACK_COLOR);
      }
    };
    img.onerror = () => resolve(FALLBACK_COLOR);
    img.src = src;
  });
}

/**
 * Hook: triggers favicon color extraction for a list of app names.
 * Returns a cache version number — include it in useMemo deps so
 * downstream computations re-run when new colors arrive.
 */
export function useFaviconColors(names: string[]): number {
  const [version, setVersion] = useState(0);

  // Stable key for the names array
  const key = names.join('\0');

  useEffect(() => {
    let cancelled = false;

    const toExtract = names.filter(
      n => !APP_COLORS[n] && !PROTOCOL_ICONS[n] && !faviconColorCache.has(n) && !pendingNames.has(n)
    );
    if (toExtract.length === 0) return;

    for (const name of toExtract) pendingNames.add(name);

    Promise.all(
      toExtract.map(async name => {
        const color = await loadImageAndExtract(resolveIconUrl(name));
        faviconColorCache.set(name, color);
        pendingNames.delete(name);
      })
    ).then(() => {
      if (!cancelled) setVersion(v => v + 1);
    });

    return () => { cancelled = true; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);

  return version;
}

export function getAppColor(name: string): string {
  return APP_COLORS[name] ?? PROTOCOL_ICONS[name]?.color ?? faviconColorCache.get(name) ?? FALLBACK_COLOR;
}
