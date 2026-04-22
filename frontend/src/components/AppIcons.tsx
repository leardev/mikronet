/** Application/protocol brand icons for the traffic page. */
import {
  Globe, Lock, Shield, Mail, Terminal, Gamepad2, MessageCircle,
  Video, Radio, Server, Wifi, MonitorSmartphone, HardDrive,
  Clock, Eye, Network,
} from 'lucide-react';
import type { ReactNode } from 'react';

interface AppIconEntry {
  icon: ReactNode;
  color: string;
}

const SIZE = 16;

const APP_ICONS: Record<string, AppIconEntry> = {
  // Web
  'HTTPS':          { icon: <Lock size={SIZE} />,              color: '#00b373' },
  'HTTPS (Alt)':    { icon: <Lock size={SIZE} />,              color: '#00b373' },
  'HTTP':           { icon: <Globe size={SIZE} />,             color: '#4da6ff' },
  'DNS':            { icon: <Server size={SIZE} />,            color: '#f5a623' },
  'DNS over TLS':   { icon: <Shield size={SIZE} />,           color: '#f5a623' },
  'mDNS':           { icon: <Wifi size={SIZE} />,              color: '#f5a623' },

  // Email
  'Email (SMTP)':   { icon: <Mail size={SIZE} />,             color: '#4da6ff' },
  'Email (POP3)':   { icon: <Mail size={SIZE} />,             color: '#4da6ff' },
  'Email (IMAP)':   { icon: <Mail size={SIZE} />,             color: '#4da6ff' },

  // Remote access
  'SSH':            { icon: <Terminal size={SIZE} />,          color: '#9ea3ad' },
  'Telnet':         { icon: <Terminal size={SIZE} />,          color: '#6b7280' },
  'RDP':            { icon: <MonitorSmartphone size={SIZE} />, color: '#006fff' },
  'VNC':            { icon: <MonitorSmartphone size={SIZE} />, color: '#006fff' },

  // VPN
  'OpenVPN':        { icon: <Shield size={SIZE} />,           color: '#f5a623' },
  'IPSec VPN':      { icon: <Shield size={SIZE} />,           color: '#f5a623' },
  'L2TP VPN':       { icon: <Shield size={SIZE} />,           color: '#f5a623' },
  'PPTP VPN':       { icon: <Shield size={SIZE} />,           color: '#f5a623' },
  'WireGuard':      { icon: <Shield size={SIZE} />,           color: '#cf4347' },
  'GRE / VPN':      { icon: <Shield size={SIZE} />,           color: '#f5a623' },

  // Gaming
  'Battle.net':     { icon: <Gamepad2 size={SIZE} />,         color: '#00aeff' },
  'Steam':          { icon: <Gamepad2 size={SIZE} />,         color: '#66c0f4' },
  'Epic Games':     { icon: <Gamepad2 size={SIZE} />,         color: '#8a8a8a' },
  'Riot Games':     { icon: <Gamepad2 size={SIZE} />,         color: '#d32936' },
  'Xbox Live':      { icon: <Gamepad2 size={SIZE} />,         color: '#2dce40' },
  'PlayStation Network': { icon: <Gamepad2 size={SIZE} />,    color: '#2e6db4' },

  // Voice / Chat
  'TeamSpeak':            { icon: <MessageCircle size={SIZE} />, color: '#2580c3' },
  'TeamSpeak (Voice)':    { icon: <MessageCircle size={SIZE} />, color: '#2580c3' },
  'Discord':              { icon: <MessageCircle size={SIZE} />, color: '#5865f2' },
  'Mumble':               { icon: <MessageCircle size={SIZE} />, color: '#9ea3ad' },
  'XMPP / Game Chat':     { icon: <MessageCircle size={SIZE} />, color: '#9ea3ad' },

  // Streaming
  'Netflix':            { icon: <Video size={SIZE} />,       color: '#e50914' },
  'YouTube / Google':   { icon: <Video size={SIZE} />,       color: '#ff0000' },
  'Twitch':             { icon: <Video size={SIZE} />,       color: '#9146ff' },
  'Spotify':            { icon: <Radio size={SIZE} />,       color: '#1db954' },
  'RTMP (Streaming)':   { icon: <Video size={SIZE} />,       color: '#f03d3d' },
  'RTSP (Streaming)':   { icon: <Video size={SIZE} />,       color: '#f03d3d' },

  // Cloud / CDN
  'Amazon / AWS':       { icon: <HardDrive size={SIZE} />,   color: '#ff9900' },
  'Microsoft / Azure':  { icon: <HardDrive size={SIZE} />,   color: '#0078d4' },
  'Cloudflare':         { icon: <Shield size={SIZE} />,      color: '#f48120' },
  'Akamai CDN':         { icon: <Globe size={SIZE} />,       color: '#009bdb' },
  'Fastly CDN':         { icon: <Globe size={SIZE} />,       color: '#ff282d' },
  'Apple':              { icon: <Globe size={SIZE} />,       color: '#a2aaad' },
  'Facebook / Meta':    { icon: <Globe size={SIZE} />,       color: '#1877f2' },

  // Mikrotik
  'Winbox':       { icon: <Server size={SIZE} />,            color: '#4da6ff' },
  'RouterOS API': { icon: <Server size={SIZE} />,            color: '#4da6ff' },

  // Network protocols
  'ICMP':   { icon: <Network size={SIZE} />,  color: '#9ca3af' },
  'OSPF':   { icon: <Network size={SIZE} />,  color: '#9ca3af' },
  'IGMP':   { icon: <Network size={SIZE} />,  color: '#9ca3af' },
  'NTP':    { icon: <Clock size={SIZE} />,    color: '#9ea3ad' },
  'SNMP':   { icon: <Eye size={SIZE} />,      color: '#9ea3ad' },
  'Syslog': { icon: <Server size={SIZE} />,   color: '#9ea3ad' },
  'DHCP':     { icon: <Wifi size={SIZE} />,       color: '#00b4d8' },
  'DHCPv6':   { icon: <Wifi size={SIZE} />,       color: '#00b4d8' },
  'FTP':      { icon: <HardDrive size={SIZE} />,  color: '#9ea3ad' },
  'TFTP':     { icon: <HardDrive size={SIZE} />,  color: '#9ea3ad' },
  'SFTP':     { icon: <HardDrive size={SIZE} />,  color: '#9ea3ad' },
  'rsync':    { icon: <HardDrive size={SIZE} />,  color: '#9ea3ad' },
  'NFS':      { icon: <HardDrive size={SIZE} />,  color: '#c084fc' },
  'SMB / CIFS':     { icon: <HardDrive size={SIZE} />,  color: '#4da6ff' },
  'NetBIOS / SMB':  { icon: <HardDrive size={SIZE} />,  color: '#4da6ff' },
  'LLMNR':    { icon: <Server size={SIZE} />,     color: '#f5a623' },
  'HTTP Proxy':     { icon: <Globe size={SIZE} />,  color: '#4da6ff' },
  'QUIC / HTTP3':   { icon: <Lock size={SIZE} />,   color: '#00b373' },

  // Database
  'MySQL':          { icon: <Server size={SIZE} />,  color: '#00a4c9' },
  'PostgreSQL':     { icon: <Server size={SIZE} />,  color: '#5b9bd5' },
  'MSSQL':          { icon: <Server size={SIZE} />,  color: '#cc2927' },
  'MongoDB':        { icon: <Server size={SIZE} />,  color: '#47a248' },
  'Redis':          { icon: <Server size={SIZE} />,  color: '#dc382d' },

  // Messaging / IoT
  'AMQP / RabbitMQ': { icon: <Server size={SIZE} />, color: '#ff6600' },
  'Kafka':          { icon: <Server size={SIZE} />,  color: '#9ea3ad' },
  'MQTT':           { icon: <Wifi size={SIZE} />,    color: '#c084fc' },

  // Auth
  'LDAP':           { icon: <Shield size={SIZE} />,  color: '#9ea3ad' },
  'Kerberos':       { icon: <Shield size={SIZE} />,  color: '#9ea3ad' },

  // VoIP
  'SIP (VoIP)':     { icon: <MessageCircle size={SIZE} />, color: '#00b4d8' },
  'RTP (VoIP)':     { icon: <MessageCircle size={SIZE} />, color: '#00b4d8' },
  'STUN / TURN':    { icon: <Network size={SIZE} />, color: '#9ea3ad' },

  // Infra
  'BGP':            { icon: <Network size={SIZE} />, color: '#9ea3ad' },
  'RIP':            { icon: <Network size={SIZE} />, color: '#9ea3ad' },
  'Docker':         { icon: <Server size={SIZE} />,  color: '#2496ed' },
  'Kubernetes API': { icon: <Server size={SIZE} />,  color: '#326ce5' },
  'Prometheus':     { icon: <Eye size={SIZE} />,     color: '#e6522c' },
  'Grafana':        { icon: <Eye size={SIZE} />,     color: '#f46800' },
  'Minecraft':      { icon: <Gamepad2 size={SIZE} />, color: '#62b44a' },
  'Supercell':      { icon: <Gamepad2 size={SIZE} />, color: '#5bc500' },
  'IPP (Printing)': { icon: <Server size={SIZE} />,  color: '#9ea3ad' },
};

export function AppIcon({ name, size: iconSize = 16 }: { name: string; size?: number }) {
  const entry = APP_ICONS[name];
  if (!entry) {
    if (name.startsWith('TCP/')) return <Lock size={iconSize} style={{ color: '#9ca3af' }} />;
    if (name.startsWith('UDP/')) return <Radio size={iconSize} style={{ color: '#9ca3af' }} />;
    return <Globe size={iconSize} style={{ color: '#9ca3af' }} />;
  }
  return <span style={{ color: entry.color, display: 'inline-flex' }}>{entry.icon}</span>;
}

export function getAppColor(name: string): string {
  return APP_ICONS[name]?.color ?? '#9ca3af';
}
