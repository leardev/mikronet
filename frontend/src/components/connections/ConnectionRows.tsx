import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { useQuery } from '@tanstack/react-query';
import { Link } from 'react-router';
import { api, type ActiveConnectionDto, type ClassificationExplainDto } from '../../api';
import { MdiIcon } from '../MdiIcon';
import { mdiArrowDown, mdiArrowUp, mdiEarth, mdiFlagOffOutline, mdiBug, mdiAlert, mdiAlertOctagon, mdiInformationOutline } from '@mdi/js';
import { AppIcon, FaviconImg, AsnIcon, isProtocolIcon } from '../AppIcons';
import { ClientIcon } from '../ClientIcon';
import { formatBytes, formatBitsPerSec, formatDuration, buildFaviconDomains, asnToFaviconDomain } from '../../utils';
import { MobileListRow, Facts } from '../MobileList';
import { clientKey, clientLabel, type DetectionSeverity } from './connectionAnalysis';
import styles from '../../pages/ConnectionsPage.module.css';
import { type SortKey, clientRef, type RowFlag } from './connectionTable';

function connectionStatus(conn: ActiveConnectionDto): { className: string; label: string } {
  if (!conn.isOpen) return { className: styles.statusClosed, label: `Closed ${formatDuration(conn.closedSeconds)} ago` };
  return conn.isActive
    ? { className: styles.statusActive, label: 'Transferring' }
    : { className: styles.statusIdle, label: `Open · no traffic for ${formatDuration(conn.idleSeconds)}` };
}

/** Mobile list item: remote host, then client · application · protocol and port; rate and volume on the right. */
export function ConnectionListRow({ conn, isNew, flag, sortKey }: { conn: ActiveConnectionDto; isNew: boolean; flag: RowFlag | undefined; sortKey: SortKey }) {
  const status = connectionStatus(conn);
  const byVolume = sortKey === 'totalBytes' || sortKey === 'rxBytes' || sortKey === 'txBytes';
  const volume = sortKey === 'rxBytes' ? conn.rxBytes : sortKey === 'txBytes' ? conn.txBytes : conn.rxBytes + conn.txBytes;
  return (
    <MobileListRow
      leading={<>
        <span role="img" className={`${styles.statusDot} ${status.className}`} aria-label={status.label} title={status.label} />
        <AppIcon name={conn.application} size={18} />
      </>}
      title={<span className={styles.mobileDest}>
        {conn.countryCode && (
          <img className={styles.flag} src={`https://flagcdn.com/w20/${conn.countryCode.toLowerCase()}.png`} alt={conn.countryCode} width={16} height={11} loading="lazy" />
        )}
        <span className={styles.cellText}>{conn.domain ?? conn.peerIp}</span>
      </span>}
      titleSuffix={<>
        {conn.isInbound && <IncomingBadge />}
        {isNew && <span className={styles.newBadge}>New</span>}
        {flag && <FlagButton flag={flag} />}
      </>}
      subtitle={<Facts items={[
        conn.clientName ?? conn.clientIp,
        conn.application,
        `${conn.protocol.toUpperCase()}${conn.port != null ? ` ${conn.port}` : ''}`,
      ]} />}
      value={byVolume ? formatBytes(volume) : formatBitsPerSec(conn.txRate + conn.rxRate)}
      subValue={byVolume ? formatBitsPerSec(conn.txRate + conn.rxRate) : formatBytes(conn.rxBytes + conn.txBytes)}
    />
  );
}

function IncomingBadge() {
  return <span className={styles.incomingBadge} title="The remote host opened this connection">Incoming</span>;
}

const FLAG_ICONS: Record<DetectionSeverity, { path: string; className: string }> = {
  critical: { path: mdiAlertOctagon, className: styles.flagCritical },
  warning: { path: mdiAlert, className: styles.flagWarning },
  info: { path: mdiInformationOutline, className: styles.flagInfo },
};

export function ConnectionRow({ conn, columns, isClientFiltered, isNew, flag, onSelectClient }: {
  conn: ActiveConnectionDto;
  columns: readonly { id: SortKey; label: string; align?: 'right' }[];
  isClientFiltered: boolean;
  isNew: boolean;
  flag: RowFlag | undefined;
  onSelectClient: (clientKey: string) => void;
}) {
  // Domains the ASN and Application columns' icons would use — if the destination's
  // favicon would resolve to the same domain, we hide it here to avoid showing the
  // identical icon twice.
  const dedupeIconDomains = useMemo(() => {
    const list: string[] = [];
    if (conn.asDomain) list.push(conn.asDomain);
    if (conn.asName) {
      const guess = asnToFaviconDomain(conn.asName);
      if (guess) list.push(guess);
    }
    if (!isProtocolIcon(conn.application)) {
      const guess = asnToFaviconDomain(conn.application);
      if (guess) list.push(guess);
    }
    return new Set(list.map(d => d.toLowerCase()));
  }, [conn.asName, conn.asDomain, conn.application]);

  // asDomain is the exact ASN owner domain, so it is the last favicon fallback before the globe
  const faviconDomains = useMemo(() => {
    const list = buildFaviconDomains(conn.domain, conn.asName);
    if (conn.asDomain && !list.some(d => d.toLowerCase() === conn.asDomain!.toLowerCase())) list.push(conn.asDomain);
    return list.filter(d => !dedupeIconDomains.has(d.toLowerCase()));
  }, [conn.domain, conn.asName, conn.asDomain, dedupeIconDomains]);
  const rate = conn.txRate + conn.rxRate;
  // The router resets this countdown on every packet, so it is the authoritative "still alive?" signal
  const expiry = conn.timeoutSeconds !== null ? `Router drops it in ${formatDuration(conn.timeoutSeconds)}` : null;
  const status = !conn.isOpen
    ? { className: styles.statusClosed, label: `Closed ${formatDuration(conn.closedSeconds)} ago` }
    : conn.isActive
      ? { className: styles.statusActive, label: `Transferring${expiry ? ` · ${expiry}` : ''}` }
      : { className: styles.statusIdle, label: `Open · no traffic for ${formatDuration(conn.idleSeconds)}${expiry ? ` · ${expiry}` : ''}` };

  const statusDot = <span role="img" className={`${styles.statusDot} ${status.className}`} aria-label={status.label} title={status.label} />;
  const clientVisible = columns.some(col => col.id === 'client');

  return (
    <tr>
      {columns.map(col => {
        switch (col.id) {
          case 'client': return (
            <td key={col.id}>
              <div className={styles.cellInner}>
                {statusDot}
                <button
                  type="button"
                  className={`${styles.clientBtn} ${isClientFiltered ? styles.clientBtnActive : ''}`}
                  onClick={() => onSelectClient(clientKey(conn))}
                  title={isClientFiltered
                    ? 'Clear client filter'
                    : `Show only ${clientLabel(conn)}${conn.clientMac ? ` · ${conn.clientMac}` : ''}`}
                >
                  <ClientIcon {...clientRef(conn)} router={conn.isRouterOriginated} size={14} className={styles.rowIcon} />
                  <span className={styles.clientName}>{conn.clientName ?? conn.clientIp}</span>
                  {conn.clientName && <span className={styles.subtle}>{conn.clientIp}</span>}
                </button>
              </div>
            </td>
          );
          case 'destination': return (
            <td key={col.id} title={`${conn.peerIp} · ${conn.countryName ?? 'Unknown country'}`}>
              <div className={styles.cellInner}>
                {!clientVisible && statusDot}
                {conn.countryCode ? (
                  <img
                    className={styles.flag}
                    src={`https://flagcdn.com/w20/${conn.countryCode.toLowerCase()}.png`}
                    alt={conn.countryCode}
                    width={16}
                    height={11}
                    loading="lazy"
                  />
                ) : (
                  <MdiIcon path={mdiFlagOffOutline} size={14} className={styles.unknownFlag} title="Unknown country" />
                )}
                {faviconDomains.length > 0 ? (
                  <FaviconImg domain={faviconDomains[0]} fallbackDomains={faviconDomains.slice(1)} size={14} className={styles.rowIcon} />
                ) : !conn.countryCode ? (
                  // Flag already shown — a second, redundant globe icon isn't needed
                  <MdiIcon path={mdiEarth} size={14} className={styles.rowIcon} />
                ) : null}
                <span className={styles.cellText}>{conn.domain ?? conn.peerIp}</span>
                {conn.domain && <span className={styles.subtle}>{conn.peerIp}</span>}
                {conn.isInbound && <IncomingBadge />}
                {isNew && <span className={styles.newBadge} title="Appeared in the last minute">New</span>}
                {flag && <FlagButton flag={flag} />}
              </div>
            </td>
          );
          case 'application': return (
            <td key={col.id} title={conn.application}>
              <div className={styles.cellInner}>
                <AppIcon name={conn.application} />
                <span className={styles.cellText}>{conn.application}</span>
                <ClassifyDebugButton conn={conn} />
              </div>
            </td>
          );
          case 'protocol': return <td key={col.id} className={styles.subtleCell}>{conn.protocol}</td>;
          case 'sourcePort': return (
            <td key={col.id} className={`${styles.thRight} ${styles.subtleCell}`} title={conn.sourcePort === null ? 'Multiple source ports' : undefined}>
              {conn.sourcePort ?? '∗'}
            </td>
          );
          case 'port': return <td key={col.id} className={styles.thRight}>{conn.port ?? '—'}</td>;
          case 'asn': return (
            <td key={col.id} className={styles.subtleCell} title={conn.asName ?? undefined}>
              {conn.asName ? (
                <div className={styles.cellInner}>
                  <AsnIcon asName={conn.asName} asDomain={conn.asDomain} size={13} />
                  <span className={styles.cellText}>{conn.asName}</span>
                </div>
              ) : '—'}
            </td>
          );
          case 'connections': return <td key={col.id} className={styles.thRight}>{conn.connectionCount}</td>;
          case 'rxBytes': return (
            <td key={col.id} className={styles.thRight}>
              <span className={styles.download}><MdiIcon path={mdiArrowDown} size={11} />{formatBytes(conn.rxBytes)}</span>
            </td>
          );
          case 'txBytes': return (
            <td key={col.id} className={styles.thRight}>
              <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={11} />{formatBytes(conn.txBytes)}</span>
            </td>
          );
          case 'totalBytes': return <td key={col.id} className={styles.thRight}>{formatBytes(conn.totalBytes)}</td>;
          case 'rate': return (
            <td key={col.id} className={`${styles.thRight} ${rate > 0 ? styles.activeRate : styles.subtleCell}`}>
              {rate > 0 ? formatBitsPerSec(rate) : '—'}
            </td>
          );
          case 'idle': return (
            <td key={col.id} className={`${styles.thRight} ${styles.subtleCell}`} title={status.label}>
              {conn.isOpen && !conn.isActive ? formatDuration(conn.idleSeconds) : '—'}
            </td>
          );
        }
      })}
    </tr>
  );
}

const HOVER_CLOSE_DELAY_MS = 250;

/**
 * A small icon button that opens a popover on hover or focus. The popover stays open while the
 * pointer moves onto it, so its links stay clickable.
 */
function HoverPopover({ className, label, title, icon, children }: {
  className: string;
  label: string;
  title?: string;
  icon: ReactNode;
  children: (open: boolean) => ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const [anchorRect, setAnchorRect] = useState<DOMRect | null>(null);
  const btnRef = useRef<HTMLButtonElement>(null);
  const closeTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const cancelClose = useCallback(() => {
    if (closeTimer.current) { clearTimeout(closeTimer.current); closeTimer.current = null; }
  }, []);

  const scheduleClose = useCallback(() => {
    cancelClose();
    closeTimer.current = setTimeout(() => setOpen(false), HOVER_CLOSE_DELAY_MS);
  }, [cancelClose]);

  const handleOpen = useCallback(() => {
    cancelClose();
    if (btnRef.current) setAnchorRect(btnRef.current.getBoundingClientRect());
    setOpen(true);
  }, [cancelClose]);

  useEffect(() => cancelClose, [cancelClose]);

  return (
    <>
      <button
        ref={btnRef}
        type="button"
        className={className}
        onMouseEnter={handleOpen}
        onMouseLeave={scheduleClose}
        onFocus={handleOpen}
        onBlur={scheduleClose}
        onClick={e => e.stopPropagation()}
        aria-label={label}
        title={title}
      >
        {icon}
      </button>
      {open && anchorRect && createPortal(
        <div
          className={styles.classifyPopover}
          style={{ top: anchorRect.bottom + 6, left: Math.max(8, Math.min(anchorRect.left, window.innerWidth - 340)) }}
          onMouseEnter={cancelClose}
          onMouseLeave={scheduleClose}
        >
          {children(open)}
        </div>,
        document.body,
      )}
    </>
  );
}

/**
 * Severity icon on a flagged row. Hovering it lists every IDS rule that flagged the flow and why,
 * in the same shape as the classification popover: the rule, then the evidence that matched.
 */
function FlagButton({ flag }: { flag: RowFlag }) {
  const icon = FLAG_ICONS[flag.severity];
  return (
    <HoverPopover
      className={`${styles.rowFlag} ${icon.className}`}
      label={`Why was this flagged? ${flag.detections.map(d => d.title).join(', ')}`}
      icon={<MdiIcon path={icon.path} size={13} />}
    >
      {() => (
        <div className={styles.classifyCandidates} style={{ marginTop: 0, paddingTop: 0, borderTop: 'none' }}>
          {flag.detections.map(d => (
            <div key={d.id} className={styles.classifyCandidate}>
              <div className={styles.classifyHeader}>
                <span className={FLAG_ICONS[d.severity].className}><MdiIcon path={FLAG_ICONS[d.severity].path} size={13} /></span>
                <span className={styles.classifyWinner}>{d.title}</span>
                <span className={styles.classifySource} title="Rule id in the IDS rules file">{d.ruleId}</span>
              </div>
              <div className={styles.classifyMeta}>{d.detail}</div>
              {d.why.length > 0 && (
                <ul className={styles.flagWhy}>
                  {d.why.map((w, i) => <li key={i}>{w}</li>)}
                </ul>
              )}
              <div className={styles.flagLinks}>
                <span>{d.ruleTitle}</span>
                {d.incidentId !== null && <Link to={`/security?incident=${d.incidentId}`}>Open incident</Link>}
              </div>
            </div>
          ))}
        </div>
      )}
    </HoverPopover>
  );
}

/**
 * Bug icon next to the application label. Hovering it fetches GET /api/v1/traffic/classify
 * with this row's evidence and shows the winning rule plus every runner-up in a popover —
 * a quick way to see *why* a connection got its label without leaving the page.
 */
function ClassifyDebugButton({ conn }: { conn: ActiveConnectionDto }) {
  return (
    <HoverPopover
      className={styles.debugBtn}
      label={`Why was this classified as ${conn.application}?`}
      title="Debug classification"
      icon={<MdiIcon path={mdiBug} size={12} />}
    >
      {open => <ClassifyPopoverBody conn={conn} open={open} />}
    </HoverPopover>
  );
}

function ClassifyPopoverBody({ conn, open }: { conn: ActiveConnectionDto; open: boolean }) {
  // An inbound flow is labelled by port and protocol alone: the rest describes the visitor
  const classifyParams = useMemo(() => (conn.isInbound ? { protocol: conn.protocol, port: conn.port } : {
    protocol: conn.protocol,
    port: conn.port,
    srcPort: conn.sourcePort,
    ip: conn.peerIp,
    hostname: conn.domain,
    cnameTarget: conn.cnameTarget,
    asName: conn.asName,
    asDomain: conn.asDomain,
  }), [conn.isInbound, conn.protocol, conn.port, conn.sourcePort, conn.peerIp, conn.domain, conn.cnameTarget, conn.asName, conn.asDomain]);

  const { data, isLoading, isError } = useQuery({
    queryKey: ['classify', classifyParams],
    queryFn: () => api.classifyTraffic(classifyParams),
    enabled: open,
    staleTime: 5 * 60 * 1000,
  });

  if (isLoading) return <div className={styles.classifyLoading}>Classifying…</div>;
  if (isError || !data) return <div className={styles.classifyLoading}>Failed to classify connection</div>;
  return <ClassifyPopoverContent result={data} inbound={conn.isInbound} />;
}

function ClassifyPopoverContent({ result, inbound }: { result: ClassificationExplainDto; inbound: boolean }) {
  const sorted = useMemo(
    () => [...result.candidates].sort((a, b) => b.score - a.score),
    [result.candidates],
  );

  return (
    <>
      <div className={styles.classifyHeader}>
        <AppIcon name={result.app} />
        <span className={styles.classifyWinner}>{result.app}</span>
        <span className={styles.classifySource}>{result.source}</span>
      </div>
      <div className={styles.classifyMeta}>
        {result.protocol}
        {result.port != null ? ` · port ${result.port}` : ''}
        {result.srcPort != null ? ` · srcPort ${result.srcPort}` : ''}
        {result.hostname ? ` · ${result.hostname}` : ''}
        {result.hostname && result.cnameTarget ? ` via ${result.cnameTarget}` : ''}
        {result.asName ? ` · ${result.asName}` : ''}
      </div>
      {inbound && <div className={styles.classifyMeta}>Incoming connection: labelled by port and protocol only</div>}
      {result.matchedName && result.matchedName !== result.hostname && (
        <div className={styles.classifyMeta}>Classified by {result.matchedName}</div>
      )}
      {sorted.length > 0 ? (
        <div className={styles.classifyCandidates}>
          {sorted.map((c, i) => (
            <div key={`${c.app}-${i}`} className={`${styles.classifyCandidate} ${c.app === result.app ? styles.classifyCandidateWinner : ''}`}>
              <div className={styles.classifyCandidateHeader}>
                <span className={styles.classifyCandidateApp}>{c.app}</span>
                <span className={styles.classifyCandidateScore}>{c.score}</span>
              </div>
              {c.evidence.length > 0 && (
                <div className={styles.classifyEvidence}>{c.evidence.join(', ')}</div>
              )}
            </div>
          ))}
        </div>
      ) : (
        <div className={styles.classifyLoading}>No rule matched — using fallback label</div>
      )}
    </>
  );
}
