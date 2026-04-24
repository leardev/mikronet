/**
 * Application/protocol brand icons for the traffic page.
 * Services with a known domain use real favicons via the backend proxy.
 * Protocol-level entries (SSH, DNS, ICMP, etc.) use lucide-react icons.
 *
 * All app name → domain and vendor keyword → domain mappings live in
 * backend/Data/app-signatures.json and are resolved via the unified
 * GET /api/v1/icons/resolve/{name} endpoint.
 */
import { useState } from 'react';
import {
  Globe, Lock, Shield, Mail, Terminal, MessageCircle,
  Video, Radio, Server, Wifi, MonitorSmartphone, HardDrive,
  Clock, Eye, Network,
} from 'lucide-react';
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
  const words = vendor.replace(/[,.()\[\]]/g, ' ').trim().split(/\s+/).filter(w => w.length > 1);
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
  const [errored, setErrored] = useState(false);
  if (!vendor) return null;
  if (errored) return <VendorPlaceholder vendor={vendor} size={size} />;
  return (
    <img
      src={`/api/v1/icons/resolve/${encodeURIComponent(vendor).replace(/%2F/gi, '/')}`}
      alt=""
      width={size}
      height={size}
      loading="lazy"
      onError={() => setErrored(true)}
      style={{ borderRadius: 3, flexShrink: 0 }}
    />
  );
}

/* ------------------------------------------------------------------ */
/*  Protocol-level icons (lucide) — these have no website favicon     */
/* ------------------------------------------------------------------ */
interface ProtocolIconEntry { icon: ReactNode; color: string }
const SIZE = 16;

const PROTOCOL_ICONS: Record<string, ProtocolIconEntry> = {
  'HTTPS': { icon: <Lock size={SIZE} />, color: '#00b373' },
  'HTTPS (Alt)': { icon: <Lock size={SIZE} />, color: '#00b373' },
  'HTTP': { icon: <Globe size={SIZE} />, color: '#4da6ff' },
  'DNS': { icon: <Server size={SIZE} />, color: '#f5a623' },
  'DNS over TLS': { icon: <Shield size={SIZE} />, color: '#f5a623' },
  'mDNS': { icon: <Wifi size={SIZE} />, color: '#f5a623' },
  'Email (SMTP)': { icon: <Mail size={SIZE} />, color: '#4da6ff' },
  'Email (POP3)': { icon: <Mail size={SIZE} />, color: '#4da6ff' },
  'Email (IMAP)': { icon: <Mail size={SIZE} />, color: '#4da6ff' },
  'SSH': { icon: <Terminal size={SIZE} />, color: '#9ea3ad' },
  'Telnet': { icon: <Terminal size={SIZE} />, color: '#6b7280' },
  'RDP': { icon: <MonitorSmartphone size={SIZE} />, color: '#006fff' },
  'VNC': { icon: <MonitorSmartphone size={SIZE} />, color: '#006fff' },
  'OpenVPN': { icon: <Shield size={SIZE} />, color: '#f5a623' },
  'IPSec VPN': { icon: <Shield size={SIZE} />, color: '#f5a623' },
  'L2TP VPN': { icon: <Shield size={SIZE} />, color: '#f5a623' },
  'PPTP VPN': { icon: <Shield size={SIZE} />, color: '#f5a623' },
  'GRE / VPN': { icon: <Shield size={SIZE} />, color: '#f5a623' },
  'ICMP': { icon: <Network size={SIZE} />, color: '#9ca3af' },
  'OSPF': { icon: <Network size={SIZE} />, color: '#9ca3af' },
  'IGMP': { icon: <Network size={SIZE} />, color: '#9ca3af' },
  'NTP': { icon: <Clock size={SIZE} />, color: '#9ea3ad' },
  'SNMP': { icon: <Eye size={SIZE} />, color: '#9ea3ad' },
  'Syslog': { icon: <Server size={SIZE} />, color: '#9ea3ad' },
  'DHCP': { icon: <Wifi size={SIZE} />, color: '#00b4d8' },
  'DHCPv6': { icon: <Wifi size={SIZE} />, color: '#00b4d8' },
  'FTP': { icon: <HardDrive size={SIZE} />, color: '#9ea3ad' },
  'TFTP': { icon: <HardDrive size={SIZE} />, color: '#9ea3ad' },
  'SFTP': { icon: <HardDrive size={SIZE} />, color: '#9ea3ad' },
  'rsync': { icon: <HardDrive size={SIZE} />, color: '#9ea3ad' },
  'NFS': { icon: <HardDrive size={SIZE} />, color: '#c084fc' },
  'SMB / CIFS': { icon: <HardDrive size={SIZE} />, color: '#4da6ff' },
  'NetBIOS / SMB': { icon: <HardDrive size={SIZE} />, color: '#4da6ff' },
  'LLMNR': { icon: <Server size={SIZE} />, color: '#f5a623' },
  'HTTP Proxy': { icon: <Globe size={SIZE} />, color: '#4da6ff' },
  'QUIC / HTTP3': { icon: <Lock size={SIZE} />, color: '#00b373' },
  'MySQL': { icon: <Server size={SIZE} />, color: '#00a4c9' },
  'PostgreSQL': { icon: <Server size={SIZE} />, color: '#5b9bd5' },
  'MSSQL': { icon: <Server size={SIZE} />, color: '#cc2927' },
  'MongoDB': { icon: <Server size={SIZE} />, color: '#47a248' },
  'Redis': { icon: <Server size={SIZE} />, color: '#dc382d' },
  'AMQP / RabbitMQ': { icon: <Server size={SIZE} />, color: '#ff6600' },
  'Kafka': { icon: <Server size={SIZE} />, color: '#9ea3ad' },
  'MQTT': { icon: <Wifi size={SIZE} />, color: '#c084fc' },
  'LDAP': { icon: <Shield size={SIZE} />, color: '#9ea3ad' },
  'Kerberos': { icon: <Shield size={SIZE} />, color: '#9ea3ad' },
  'SIP (VoIP)': { icon: <MessageCircle size={SIZE} />, color: '#00b4d8' },
  'RTP (VoIP)': { icon: <MessageCircle size={SIZE} />, color: '#00b4d8' },
  'STUN / TURN': { icon: <Network size={SIZE} />, color: '#9ea3ad' },
  'BGP': { icon: <Network size={SIZE} />, color: '#9ea3ad' },
  'RIP': { icon: <Network size={SIZE} />, color: '#9ea3ad' },
  'Kubernetes API': { icon: <Server size={SIZE} />, color: '#326ce5' },
  'Prometheus': { icon: <Eye size={SIZE} />, color: '#e6522c' },
  'Grafana': { icon: <Eye size={SIZE} />, color: '#f46800' },
  'IPP (Printing)': { icon: <Server size={SIZE} />, color: '#9ea3ad' },
  'RTMP (Streaming)': { icon: <Video size={SIZE} />, color: '#f03d3d' },
  'RTSP (Streaming)': { icon: <Video size={SIZE} />, color: '#f03d3d' },
  'TeamSpeak (Voice)': { icon: <MessageCircle size={SIZE} />, color: '#2580c3' },
  'Mumble': { icon: <MessageCircle size={SIZE} />, color: '#9ea3ad' },
  'XMPP / Game Chat': { icon: <MessageCircle size={SIZE} />, color: '#9ea3ad' },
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
/*  FaviconImg — cached <img> with error fallback                     */
/*  Supports optional fallbackDomain to try before showing Globe      */
/* ------------------------------------------------------------------ */
export function FaviconImg({ domain, fallbackDomain, size = 16, className }: { domain: string; fallbackDomain?: string; size?: number; className?: string }) {
  const [level, setLevel] = useState(0); // 0 = primary, 1 = fallback, 2 = globe
  if (level >= 2 || (level === 1 && !fallbackDomain)) return <Globe size={size} style={{ color: '#9ca3af' }} />;
  const activeDomain = level === 0 ? domain : fallbackDomain!;
  return (
    <img
      src={`/api/v1/icons/${encodeURIComponent(activeDomain)}`}
      alt=""
      width={size}
      height={size}
      loading="lazy"
      onError={() => setLevel(l => l + (l === 0 && !fallbackDomain ? 2 : 1))}
      className={className}
      style={{ borderRadius: 3, flexShrink: 0 }}
    />
  );
}

/* ------------------------------------------------------------------ */
/*  ResolveIcon — uses unified /api/v1/icons/resolve/{name}           */
/*  Falls back to a provided fallback element on error/404            */
/* ------------------------------------------------------------------ */
function ResolveIcon({ name, size = 16, fallback }: { name: string; size?: number; fallback: ReactNode }) {
  const [errored, setErrored] = useState(false);
  if (errored) return <>{fallback}</>;
  return (
    <img
      src={`/api/v1/icons/resolve/${encodeURIComponent(name).replace(/%2F/gi, '/')}`}
      alt=""
      width={size}
      height={size}
      loading="lazy"
      onError={() => setErrored(true)}
      style={{ borderRadius: 3, flexShrink: 0 }}
    />
  );
}

/* ------------------------------------------------------------------ */
/*  AppIcon — primary export, renders favicon or lucide icon          */
/* ------------------------------------------------------------------ */
export function AppIcon({ name, size: iconSize = 16 }: { name: string; size?: number }) {
  // 1. Try protocol icon (instant, no network request)
  const proto = PROTOCOL_ICONS[name];
  if (proto) return <span style={{ color: proto.color, display: 'inline-flex' }}>{proto.icon}</span>;

  // 2. Generic fallback by prefix
  if (name.startsWith('TCP/')) return <Lock size={iconSize} style={{ color: '#9ca3af' }} />;
  if (name.startsWith('UDP/')) return <Radio size={iconSize} style={{ color: '#9ca3af' }} />;

  // 3. Try unified resolve endpoint (iconDomains → vendorDomains → DDG)
  return (
    <ResolveIcon
      name={name}
      size={iconSize}
      fallback={<Globe size={iconSize} style={{ color: '#9ca3af' }} />}
    />
  );
}

export function getAppColor(name: string): string {
  return APP_COLORS[name] ?? PROTOCOL_ICONS[name]?.color ?? '#9ca3af';
}
