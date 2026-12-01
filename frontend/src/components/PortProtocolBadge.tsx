import styles from './PortProtocolBadge.module.css';

function normalized(protocol: string | null | undefined): string {
  return protocol?.trim().toLowerCase() ?? '';
}

/** "TCP", "UDP", "TCP/UDP" (merged rows), or null when there is no protocol. */
export function formatProtocolLabel(protocol: string | null | undefined): string | null {
  const p = normalized(protocol);
  if (!p) return null;
  if (p.includes('tcp') && p.includes('udp')) return 'TCP/UDP';
  return p.toUpperCase();
}

/** The port as text, or null when there is none (ICMP has no ports). */
export function formatPortLabel(port: number | null | undefined, protocol: string | null | undefined): string | null {
  if (port === null || port === undefined || port <= 0) return null;
  const p = normalized(protocol);
  if (p === 'icmp' || p === 'icmpv6') return null;
  return String(port);
}

function toneClass(protocol: string | null | undefined): string {
  const p = normalized(protocol);
  if (p.includes('tcp') && p.includes('udp')) return styles.mixed;
  if (p === 'tcp') return styles.tcp;
  if (p === 'udp') return styles.udp;
  return styles.neutral;
}

/**
 * Protocol and port pills for a destination, coloured by protocol. Renders nothing for a missing
 * protocol or port; `portPrefix` (e.g. "Port ") goes before the number.
 */
export function PortProtocolBadge({
  protocol,
  port,
  showProtocol = true,
  portPrefix = '',
}: {
  protocol: string | null | undefined;
  port?: number | null;
  showProtocol?: boolean;
  portPrefix?: string;
}) {
  const protocolLabel = showProtocol ? formatProtocolLabel(protocol) : null;
  const portLabel = formatPortLabel(port, protocol);
  const tone = toneClass(protocol);
  return (
    <>
      {protocolLabel && <span className={`${styles.badge} ${styles.protocol} ${tone}`}>{protocolLabel}</span>}
      {portLabel && <span className={`${styles.badge} ${styles.port} ${tone}`}>{portPrefix}{portLabel}</span>}
    </>
  );
}
