import { useCallback, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { useQuery, keepPreviousData } from '@tanstack/react-query';
import { api, type ActiveConnectionDto, type ClassificationExplainDto, type ClientDto } from '../api';
import { Card, EmptyState, SkeletonTable, NumberStepper } from '../components/ui';
import { MdiIcon } from '../components/MdiIcon';
import { mdiSwapHorizontal, mdiArrowDown, mdiArrowUp, mdiRouter, mdiEarth, mdiFlagOffOutline, mdiBug } from '@mdi/js';
import { AppIcon, FaviconImg, AsnIcon, isProtocolIcon } from '../components/AppIcons';
import { DeviceIcon, guessIcon } from '../components/DeviceIcon';
import { formatBytes, formatBitsPerSec, buildFaviconDomains, asnToFaviconDomain } from '../utils';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { SortableHeader } from '../components/SortableHeader';
import { FilterCombobox, type FilterComboboxOption } from '../components/FilterCombobox';
import { useResizableColumns } from '../hooks/useResizableColumns';
import { useUrlState, useUrlArrayState } from '../hooks/useUrlState';
import styles from './ConnectionsPage.module.css';

type SortKey = 'client' | 'destination' | 'application' | 'protocol' | 'port' | 'sourcePort' | 'asn' | 'connections' | 'rxBytes' | 'txBytes' | 'totalBytes' | 'rate' | 'idle';
type SortDir = 'asc' | 'desc';

/** Fixed auto-refresh interval — the manual refresh button covers the rest. */
const REFRESH_SECONDS = 5;

/** How long a connection stays listed after the router has torn it down. */
const CLOSED_LIMITS = [
  { label: 'Hide', value: '0' },
  { label: '15s', value: '15' },
  { label: '30s', value: '30' },
  { label: '1m', value: '60' },
  { label: '5m', value: '300' },
];
const DEFAULT_CLOSED_LIMIT = '30';

// Client, destination and ASN share any width left over on wide screens
const FLEX_COLUMNS = [1, 2, 7];

function formatSeconds(seconds: number | null): string {
  if (seconds === null || seconds < 0) return '—';
  if (seconds < 60) return `${Math.round(seconds)}s`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m ${Math.round(seconds % 60)}s`;
  if (seconds < 86400) return `${Math.floor(seconds / 3600)}h ${Math.floor((seconds % 3600) / 60)}m`;
  return `${Math.floor(seconds / 86400)}d ${Math.floor((seconds % 86400) / 3600)}h`;
}

function clientLabel(c: ActiveConnectionDto): string {
  return c.clientName ?? c.clientIp;
}

/**
 * Real client icons (matching the Clients page): explicit user-set icon, or the same
 * hostname/vendor guess the Clients page falls back to. Keyed by MAC (primary) and IP
 * (secondary, for hosts without a MAC match e.g. some IPv6-only entries).
 */
function buildClientIconMap(clientsList: ClientDto[] | undefined): { byMac: Map<string, string>; byIp: Map<string, string> } {
  const byMac = new Map<string, string>();
  const byIp = new Map<string, string>();
  for (const c of clientsList ?? []) {
    const icon = c.icon && c.icon !== 'unknown' ? c.icon : guessIcon(c.hostname, c.macVendor);
    byMac.set(c.macAddress.toUpperCase(), icon);
    if (c.ipAddress) byIp.set(c.ipAddress, icon);
    if (c.ipv6Address) {
      for (const ip6 of c.ipv6Address.split(',').map(s => s.trim()).filter(Boolean)) byIp.set(ip6, icon);
    }
  }
  return { byMac, byIp };
}

function resolveClientIcon(conn: ActiveConnectionDto, map: { byMac: Map<string, string>; byIp: Map<string, string> }): string {
  if (conn.clientMac) {
    const icon = map.byMac.get(conn.clientMac.toUpperCase());
    if (icon) return icon;
  }
  return map.byIp.get(conn.clientIp) ?? conn.clientIcon ?? 'unknown';
}

/**
 * Stable identity for a client across all of its addresses. MAC is the merge key used
 * throughout the backend, so a dual-stack host collapses into a single entry.
 */
function clientKey(c: ActiveConnectionDto): string {
  return c.clientMac?.toUpperCase() ?? c.clientIp;
}

function destinationLabel(c: ActiveConnectionDto): string {
  return c.domain ?? c.peerIp;
}

function getSortValue(c: ActiveConnectionDto, key: SortKey): string | number {
  switch (key) {
    case 'client': return clientLabel(c).toLowerCase();
    case 'destination': return destinationLabel(c).toLowerCase();
    case 'application': return c.application.toLowerCase();
    case 'protocol': return c.protocol.toLowerCase();
    case 'port': return c.port ?? -1;
    case 'sourcePort': return c.sourcePort ?? -1;
    case 'asn': return (c.asName ?? '').toLowerCase();
    case 'connections': return c.connectionCount;
    case 'rxBytes': return c.rxBytes;
    case 'txBytes': return c.txBytes;
    case 'totalBytes': return c.totalBytes;
    case 'rate': return c.txRate + c.rxRate;
    case 'idle': return c.isActive ? -1 : (c.idleSeconds ?? -1);
    default: return 0;
  }
}

export function ConnectionsPage() {
  const [sortKey, setSortKey] = useState<SortKey>('rate');
  const [sortDir, setSortDir] = useState<SortDir>('desc');
  const [clientFilter, setClientFilter] = useUrlArrayState('client');
  const [destinationFilter, setDestinationFilter] = useUrlState('destination');
  const [protocolFilter, setProtocolFilter] = useUrlArrayState('protocol');
  const [applicationFilter, setApplicationFilter] = useUrlArrayState('application');
  const [srcPortFilter, setSrcPortFilter] = useUrlState('srcPort');
  const [dstPortFilter, setDstPortFilter] = useUrlState('dstPort');
  const [asnFilter, setAsnFilter] = useUrlArrayState('asn');
  const [closedLimit, setClosedLimit] = useUrlState<string>('closed', DEFAULT_CLOSED_LIMIT);
  const [hideIdle, setHideIdle] = useUrlState<string>('hideIdle');

  const { data, isLoading } = useQuery({
    queryKey: ['connections-active', closedLimit],
    queryFn: () => api.getActiveConnections(2000, Number(closedLimit ?? DEFAULT_CLOSED_LIMIT)),
    refetchInterval: REFRESH_SECONDS * 1000,
    placeholderData: keepPreviousData,
  });

  // Real client roster (same source the Clients page uses) so filter/row icons match exactly.
  const { data: clientsList } = useQuery({
    queryKey: ['clients'],
    queryFn: () => api.getClients(),
    staleTime: 5 * 60 * 1000,
  });
  const clientIconMap = useMemo(() => buildClientIconMap(clientsList), [clientsList]);

  const connections = useMemo(() => data ?? [], [data]);

  // Options for the client picker — keyed by MAC so every address of a host shares one entry.
  const clients = useMemo(() => {
    const map = new Map<string, { label: string; addresses: Set<string>; icon: ReactNode }>();
    for (const c of connections) {
      const key = clientKey(c);
      let entry = map.get(key);
      if (!entry) {
        const icon = c.isRouterOriginated
          ? <MdiIcon path={mdiRouter} size={14} />
          : <DeviceIcon icon={resolveClientIcon(c, clientIconMap)} size={14} />;
        entry = { label: c.clientName ?? c.clientMac ?? c.clientIp, addresses: new Set(), icon };
        map.set(key, entry);
      }
      entry.addresses.add(c.clientIp);
    }
    const options: FilterComboboxOption[] = [...map].map(([key, { label, addresses, icon }]) => ({
      value: key,
      label,
      sublabel: [...addresses].join(', '),
      icon,
    }));
    // Keep a filtered-out client selectable even once its last flow expires
    for (const key of clientFilter) {
      if (!map.has(key)) options.push({ value: key, label: key });
    }
    return options.sort((a, b) => a.label.localeCompare(b.label, undefined, { numeric: true }));
  }, [connections, clientFilter, clientIconMap]);

  const protocols = useMemo(
    () => [...new Set(connections.map(c => c.protocol))].sort((a, b) => a.localeCompare(b)).map(p => ({ value: p, label: p })),
    [connections],
  );

  const applications = useMemo(
    () => [...new Set(connections.map(c => c.application))].sort((a, b) => a.localeCompare(b)).map(a => ({ value: a, label: a, icon: <AppIcon name={a} size={14} /> })),
    [connections],
  );

  const asns = useMemo(() => {
    const map = new Map<string, string | null>();
    for (const c of connections) {
      if (c.asName && !map.has(c.asName)) map.set(c.asName, c.asDomain ?? null);
    }
    return [...map]
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([asName, asDomain]) => ({ value: asName, label: asName, icon: <AsnIcon asName={asName} asDomain={asDomain} size={14} /> }));
  }, [connections]);

  const filtered = useMemo(() => {
    const srcPort = srcPortFilter ? Number(srcPortFilter) : null;
    const dstPort = dstPortFilter ? Number(dstPortFilter) : null;
    const destination = destinationFilter?.trim().toLowerCase();
    return connections.filter(c => {
      if (hideIdle && !c.isActive) return false;
      if (protocolFilter.size > 0 && !protocolFilter.has(c.protocol)) return false;
      if (applicationFilter.size > 0 && !applicationFilter.has(c.application)) return false;
      if (srcPort !== null && !Number.isNaN(srcPort) && c.sourcePort !== srcPort) return false;
      if (dstPort !== null && !Number.isNaN(dstPort) && c.port !== dstPort) return false;
      if (destination && !`${c.domain ?? ''} ${c.peerIp}`.toLowerCase().includes(destination)) return false;
      if (asnFilter.size > 0 && (!c.asName || !asnFilter.has(c.asName))) return false;
      if (clientFilter.size > 0 && !clientFilter.has(clientKey(c))) return false;
      return true;
    });
  }, [connections, clientFilter, destinationFilter, protocolFilter, applicationFilter, srcPortFilter, dstPortFilter, asnFilter, hideIdle]);

  const sorted = useMemo(() => {
    return [...filtered].sort((a, b) => {
      const av = getSortValue(a, sortKey);
      const bv = getSortValue(b, sortKey);
      const cmp = typeof av === 'number' && typeof bv === 'number'
        ? av - bv
        : String(av).localeCompare(String(bv));
      return sortDir === 'asc' ? cmp : -cmp;
    });
  }, [filtered, sortKey, sortDir]);

  const totals = useMemo(() => ({
    clients: new Set(filtered.map(clientKey)).size,
    connections: filtered.reduce((sum, c) => sum + c.connectionCount, 0),
    rxRate: filtered.reduce((sum, c) => sum + c.rxRate, 0),
    txRate: filtered.reduce((sum, c) => sum + c.txRate, 0),
  }), [filtered]);

  function toggleSort(key: SortKey) {
    if (sortKey === key) setSortDir(d => d === 'asc' ? 'desc' : 'asc');
    else { setSortKey(key); setSortDir(key === 'client' || key === 'destination' || key === 'application' || key === 'asn' ? 'asc' : 'desc'); }
  }

  const hasFilters = clientFilter.size > 0 || !!destinationFilter || protocolFilter.size > 0 || applicationFilter.size > 0 || !!srcPortFilter || !!dstPortFilter || asnFilter.size > 0 || !!hideIdle;

  function clearFilters() {
    setClientFilter(new Set());
    setDestinationFilter(null);
    setProtocolFilter(new Set());
    setApplicationFilter(new Set());
    setSrcPortFilter(null);
    setDstPortFilter(null);
    setAsnFilter(new Set());
    setHideIdle(null);
  }

  const { widths: colWidths, startResize, activeCol } = useResizableColumns(
    'connections-cols-v5',
    [34, 280, 300, 170, 70, 80, 80, 240, 70, 110, 110, 110, 110, 100],
  );

  const observerRef = useRef<ResizeObserver | null>(null);
  const [tableWidth, setTableWidth] = useState(0);
  const tableWrapRef = useCallback((node: HTMLDivElement | null) => {
    observerRef.current?.disconnect();
    observerRef.current = null;
    if (node) {
      const observer = new ResizeObserver(entries => {
        for (const e of entries) setTableWidth(e.contentRect.width);
      });
      observer.observe(node);
      observerRef.current = observer;
    }
  }, []);

  const minTableWidth = colWidths.reduce((a, b) => a + b, 0);
  const displayWidths = useMemo(() => {
    const extra = tableWidth - minTableWidth;
    if (extra <= 0) return colWidths;
    const share = Math.floor(extra / FLEX_COLUMNS.length);
    return colWidths.map((w, i) => (FLEX_COLUMNS.includes(i) ? w + share : w));
  }, [colWidths, tableWidth, minTableWidth]);

  return (
    <div className={styles.page}>
      <PageHeader
        title="Live Connections"
        subtitle={`Updated every ${REFRESH_SECONDS}s`}
      >
        <RefreshButton queryKeys={['connections-active']} />
      </PageHeader>

      <div className={styles.filters}>
        <FilterCombobox label="Clients" options={clients} selected={clientFilter} onChange={setClientFilter} />
        <FilterCombobox label="Protocols" options={protocols} selected={protocolFilter} onChange={setProtocolFilter} />
        <FilterCombobox label="Applications" options={applications} selected={applicationFilter} onChange={setApplicationFilter} />
        <input
          className={styles.destinationInput}
          type="search"
          placeholder="Destination IP or host"
          value={destinationFilter ?? ''}
          onChange={e => setDestinationFilter(e.target.value || null)}
        />
        <NumberStepper
          className={styles.portStepper}
          min={0}
          max={65535}
          placeholder="Src port"
          value={srcPortFilter ? Number(srcPortFilter) : ''}
          onChange={v => setSrcPortFilter(v === '' ? null : String(v))}
          aria-label="Source port"
        />
        <NumberStepper
          className={styles.portStepper}
          min={0}
          max={65535}
          placeholder="Dst port"
          value={dstPortFilter ? Number(dstPortFilter) : ''}
          onChange={v => setDstPortFilter(v === '' ? null : String(v))}
          aria-label="Destination port"
        />
        <FilterCombobox label="ASN" options={asns} selected={asnFilter} onChange={setAsnFilter} />
        <label className={styles.idleLabel}>
          Keep closed
          <select className={styles.filterSelect} value={closedLimit ?? DEFAULT_CLOSED_LIMIT} onChange={e => setClosedLimit(e.target.value)}>
            {CLOSED_LIMITS.map(o => <option key={o.value} value={o.value}>{o.label}</option>)}
          </select>
        </label>
        <label className={styles.idleLabel}>
          <input type="checkbox" checked={!!hideIdle} onChange={e => setHideIdle(e.target.checked ? '1' : null)} />
          Only transferring
        </label>
        {hasFilters && (
          <button className={styles.clearBtn} onClick={clearFilters}>Clear filters</button>
        )}
      </div>

      <div className={styles.stats}>
        <div className={styles.statItem}>
          <span className={styles.statValue}>{totals.connections.toLocaleString()}</span>
          <span className={styles.statLabel}>Connections</span>
        </div>
        <div className={styles.statItem}>
          <span className={styles.statValue}>{sorted.length.toLocaleString()}</span>
          <span className={styles.statLabel}>Flows</span>
        </div>
        <div className={styles.statItem}>
          <span className={styles.statValue}>{totals.clients.toLocaleString()}</span>
          <span className={styles.statLabel}>Clients</span>
        </div>
        <div className={styles.statItem}>
          <span className={`${styles.statValue} ${styles.download}`}>{formatBitsPerSec(totals.rxRate)}</span>
          <span className={styles.statLabel}>Download</span>
        </div>
        <div className={styles.statItem}>
          <span className={`${styles.statValue} ${styles.upload}`}>{formatBitsPerSec(totals.txRate)}</span>
          <span className={styles.statLabel}>Upload</span>
        </div>
      </div>

      <Card>
        {isLoading ? (
          <SkeletonTable cols={14} rows={12} />
        ) : sorted.length === 0 ? (
          <EmptyState
            icon={<MdiIcon path={mdiSwapHorizontal} size={24} />}
            title="No active connections"
            description={hasFilters ? 'No connections match the current filters.' : 'Connections appear once a RouterOS router is polled.'}
          />
        ) : (
          <div className={styles.tableWrap} ref={tableWrapRef}>
            <table className={styles.table} style={{ width: '100%', minWidth: minTableWidth }}>
              <colgroup>
                {displayWidths.map((w, i) => <col key={i} style={{ width: w }} />)}
              </colgroup>
              <thead>
                <tr>
                  <th className={styles.statusHeader} title="Filled green: transferring · Hollow green: open, idle · Grey: closed" />
                  <SortableHeader label="Client" sortId="client" colIndex={1} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                  <SortableHeader label="Destination" sortId="destination" colIndex={2} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                  <SortableHeader label="Application" sortId="application" colIndex={3} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                  <SortableHeader label="Proto" sortId="protocol" colIndex={4} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                  <SortableHeader label="Src Port" sortId="sourcePort" align="right" colIndex={5} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                  <SortableHeader label="Dst Port" sortId="port" align="right" colIndex={6} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                  <SortableHeader label="ASN" sortId="asn" colIndex={7} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                  <SortableHeader label="Conns" sortId="connections" align="right" colIndex={8} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                  <SortableHeader label="Download" sortId="rxBytes" align="right" colIndex={9} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                  <SortableHeader label="Upload" sortId="txBytes" align="right" colIndex={10} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                  <SortableHeader label="Total" sortId="totalBytes" align="right" colIndex={11} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                  <SortableHeader label="Rate" sortId="rate" align="right" colIndex={12} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                  <SortableHeader label="Idle" sortId="idle" align="right" colIndex={13} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                </tr>
              </thead>
              <tbody>
                {sorted.map(c => (
                  <ConnectionRow
                    key={c.id}
                    conn={c}
                    clientIconMap={clientIconMap}
                    isClientFiltered={clientFilter.has(clientKey(c))}
                    onSelectClient={key => {
                      const next = new Set(clientFilter);
                      if (next.has(key)) next.delete(key);
                      else next.add(key);
                      setClientFilter(next);
                    }}
                  />
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>
    </div>
  );
}

function ConnectionRow({ conn, clientIconMap, isClientFiltered, onSelectClient }: {
  conn: ActiveConnectionDto;
  clientIconMap: { byMac: Map<string, string>; byIp: Map<string, string> };
  isClientFiltered: boolean;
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
  const expiry = conn.timeoutSeconds !== null ? `Router drops it in ${formatSeconds(conn.timeoutSeconds)}` : null;
  const status = !conn.isOpen
    ? { className: styles.statusClosed, label: `Closed ${formatSeconds(conn.closedSeconds)} ago` }
    : conn.isActive
      ? { className: styles.statusActive, label: `Transferring${expiry ? ` · ${expiry}` : ''}` }
      : { className: styles.statusIdle, label: `Open · no traffic for ${formatSeconds(conn.idleSeconds)}${expiry ? ` · ${expiry}` : ''}` };

  return (
    <tr>
      <td className={styles.statusCell} title={status.label}>
        <span className={`${styles.statusDot} ${status.className}`} aria-label={status.label} />
      </td>
      <td>
        <button
          type="button"
          className={`${styles.clientBtn} ${isClientFiltered ? styles.clientBtnActive : ''}`}
          onClick={() => onSelectClient(clientKey(conn))}
          title={isClientFiltered
            ? 'Clear client filter'
            : `Show only ${clientLabel(conn)}${conn.clientMac ? ` · ${conn.clientMac}` : ''}`}
        >
          {conn.isRouterOriginated
            ? <MdiIcon path={mdiRouter} size={14} className={styles.rowIcon} />
            : <DeviceIcon icon={resolveClientIcon(conn, clientIconMap)} size={14} className={styles.rowIcon} />}
          <span className={styles.clientName}>{conn.clientName ?? conn.clientIp}</span>
          {conn.clientName && <span className={styles.subtle}>{conn.clientIp}</span>}
        </button>
      </td>
      <td title={`${conn.peerIp} · ${conn.countryName ?? 'Unknown country'}`}>
        <div className={styles.cellInner}>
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
        </div>
      </td>
      <td title={conn.application}>
        <div className={styles.cellInner}>
          <AppIcon name={conn.application} />
          <span className={styles.cellText}>{conn.application}</span>
          <ClassifyDebugButton conn={conn} />
        </div>
      </td>
      <td className={styles.subtleCell}>{conn.protocol}</td>
      <td className={`${styles.thRight} ${styles.subtleCell}`} title={conn.sourcePort === null ? 'Multiple source ports' : undefined}>
        {conn.sourcePort ?? '∗'}
      </td>
      <td className={styles.thRight}>{conn.port ?? '—'}</td>
      <td className={styles.subtleCell} title={conn.asName ?? undefined}>
        {conn.asName ? (
          <div className={styles.cellInner}>
            <AsnIcon asName={conn.asName} asDomain={conn.asDomain} size={13} />
            <span className={styles.cellText}>{conn.asName}</span>
          </div>
        ) : '—'}
      </td>
      <td className={styles.thRight}>{conn.connectionCount}</td>
      <td className={styles.thRight}>
        <span className={styles.download}><MdiIcon path={mdiArrowDown} size={11} />{formatBytes(conn.rxBytes)}</span>
      </td>
      <td className={styles.thRight}>
        <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={11} />{formatBytes(conn.txBytes)}</span>
      </td>
      <td className={styles.thRight}>{formatBytes(conn.totalBytes)}</td>
      <td className={`${styles.thRight} ${rate > 0 ? styles.activeRate : styles.subtleCell}`}>
        {rate > 0 ? formatBitsPerSec(rate) : '—'}
      </td>
      <td className={`${styles.thRight} ${styles.subtleCell}`} title={status.label}>
        {conn.isOpen && !conn.isActive ? formatSeconds(conn.idleSeconds) : '—'}
      </td>
    </tr>
  );
}

const CLASSIFY_HOVER_DELAY_MS = 250;

/**
 * Bug icon next to the application label. Hovering it fetches GET /api/v1/traffic/classify
 * with this row's evidence and shows the winning rule plus every runner-up in a popover —
 * a quick way to see *why* a connection got its label without leaving the page.
 */
function ClassifyDebugButton({ conn }: { conn: ActiveConnectionDto }) {
  const [open, setOpen] = useState(false);
  const [anchorRect, setAnchorRect] = useState<DOMRect | null>(null);
  const btnRef = useRef<HTMLButtonElement>(null);
  const closeTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const cancelClose = useCallback(() => {
    if (closeTimer.current) { clearTimeout(closeTimer.current); closeTimer.current = null; }
  }, []);

  const scheduleClose = useCallback(() => {
    cancelClose();
    closeTimer.current = setTimeout(() => setOpen(false), CLASSIFY_HOVER_DELAY_MS);
  }, [cancelClose]);

  const handleOpen = useCallback(() => {
    cancelClose();
    if (btnRef.current) setAnchorRect(btnRef.current.getBoundingClientRect());
    setOpen(true);
  }, [cancelClose]);

  const classifyParams = useMemo(() => ({
    protocol: conn.protocol,
    port: conn.port,
    srcPort: conn.sourcePort,
    ip: conn.peerIp,
    hostname: conn.domain,
    asName: conn.asName,
    asDomain: conn.asDomain,
  }), [conn.protocol, conn.port, conn.sourcePort, conn.peerIp, conn.domain, conn.asName, conn.asDomain]);

  const { data, isLoading, isError } = useQuery({
    queryKey: ['classify', classifyParams],
    queryFn: () => api.classifyTraffic(classifyParams),
    enabled: open,
    staleTime: 5 * 60 * 1000,
  });

  return (
    <>
      <button
        ref={btnRef}
        type="button"
        className={styles.debugBtn}
        onMouseEnter={handleOpen}
        onMouseLeave={scheduleClose}
        onFocus={handleOpen}
        onBlur={scheduleClose}
        onClick={e => e.stopPropagation()}
        aria-label={`Why was this classified as ${conn.application}?`}
        title="Debug classification"
      >
        <MdiIcon path={mdiBug} size={12} />
      </button>
      {open && anchorRect && createPortal(
        <div
          className={styles.classifyPopover}
          style={{ top: anchorRect.bottom + 6, left: Math.min(anchorRect.left, window.innerWidth - 340) }}
          onMouseEnter={cancelClose}
          onMouseLeave={scheduleClose}
        >
          {isLoading ? (
            <div className={styles.classifyLoading}>Classifying…</div>
          ) : isError || !data ? (
            <div className={styles.classifyLoading}>Failed to classify connection</div>
          ) : (
            <ClassifyPopoverContent result={data} />
          )}
        </div>,
        document.body,
      )}
    </>
  );
}

function ClassifyPopoverContent({ result }: { result: ClassificationExplainDto }) {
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
        {result.asName ? ` · ${result.asName}` : ''}
      </div>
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
