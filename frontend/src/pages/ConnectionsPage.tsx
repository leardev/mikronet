import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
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
import { ColumnPicker } from '../components/ColumnPicker';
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

/** Every data column, in display order. Index 0 of the width array is the fixed status dot. */
const COLUMNS: readonly { id: SortKey; label: string; align?: 'right' }[] = [
  { id: 'client', label: 'Client' },
  { id: 'destination', label: 'Destination' },
  { id: 'application', label: 'Application' },
  { id: 'protocol', label: 'Proto' },
  { id: 'sourcePort', label: 'Src Port', align: 'right' },
  { id: 'port', label: 'Dst Port', align: 'right' },
  { id: 'asn', label: 'ASN' },
  { id: 'connections', label: 'Conns', align: 'right' },
  { id: 'rxBytes', label: 'Download', align: 'right' },
  { id: 'txBytes', label: 'Upload', align: 'right' },
  { id: 'totalBytes', label: 'Total', align: 'right' },
  { id: 'rate', label: 'Rate', align: 'right' },
  { id: 'idle', label: 'Idle', align: 'right' },
];
const COLUMN_WIDTH_INDEX: Record<SortKey, number> = Object.fromEntries(COLUMNS.map((c, i) => [c.id, i + 1])) as Record<SortKey, number>;
const COLUMNS_STORAGE_KEY = 'connections-visible-cols-v1';

// Client, destination and ASN share any width left over on wide screens
const FLEX_COLUMNS = [1, 2, 7];

function loadVisibleColumns(): Set<SortKey> {
  try {
    const raw = localStorage.getItem(COLUMNS_STORAGE_KEY);
    if (raw) {
      const parsed: unknown = JSON.parse(raw);
      if (Array.isArray(parsed)) {
        // Filtered through COLUMNS so a renamed or removed column can't resurrect a broken layout
        const ids = COLUMNS.filter(c => parsed.includes(c.id)).map(c => c.id);
        if (ids.length > 0) return new Set(ids);
      }
    }
  } catch { /* ignore */ }
  return new Set(COLUMNS.map(c => c.id));
}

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

type ClientInfo = { icon: string; name: string };
type ClientLookup = { byMac: Map<string, ClientInfo>; byIp: Map<string, ClientInfo> };

/**
 * Real client names and icons (matching the Clients page): explicit user-set icon, or the same
 * hostname/vendor guess the Clients page falls back to. Keyed by MAC (primary) and IP
 * (secondary, for hosts without a MAC match e.g. some IPv6-only entries).
 */
function buildClientLookup(clientsList: ClientDto[] | undefined): ClientLookup {
  const byMac = new Map<string, ClientInfo>();
  const byIp = new Map<string, ClientInfo>();
  for (const c of clientsList ?? []) {
    const info: ClientInfo = {
      icon: c.icon && c.icon !== 'unknown' ? c.icon : guessIcon(c.hostname, c.macVendor),
      name: c.displayName ?? c.hostname ?? c.macAddress,
    };
    byMac.set(c.macAddress.toUpperCase(), info);
    if (c.ipAddress) byIp.set(c.ipAddress, info);
    if (c.ipv6Address) {
      for (const ip6 of c.ipv6Address.split(',').map(s => s.trim()).filter(Boolean)) byIp.set(ip6, info);
    }
  }
  return { byMac, byIp };
}

function lookupClient(conn: ActiveConnectionDto, map: ClientLookup): ClientInfo | undefined {
  if (conn.clientMac) {
    const info = map.byMac.get(conn.clientMac.toUpperCase());
    if (info) return info;
  }
  return map.byIp.get(conn.clientIp);
}

function resolveClientIcon(conn: ActiveConnectionDto, map: ClientLookup): string {
  return lookupClient(conn, map)?.icon ?? conn.clientIcon ?? 'unknown';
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
  const [visibleColumns, setVisibleColumns] = useState<Set<SortKey>>(loadVisibleColumns);

  useEffect(() => {
    try { localStorage.setItem(COLUMNS_STORAGE_KEY, JSON.stringify([...visibleColumns])); } catch { /* ignore */ }
  }, [visibleColumns]);

  const columns = useMemo(() => COLUMNS.filter(c => visibleColumns.has(c.id)), [visibleColumns]);

  // Sent to the server so the result cap is applied *after* the client filter — otherwise a
  // quiet host's flows can fall outside the cap and the table looks empty until the next poll.
  const clientFilterParam = useMemo(() => [...clientFilter].sort(), [clientFilter]);

  const { data, isLoading, isFetching } = useQuery({
    queryKey: ['connections-active', closedLimit, clientFilterParam],
    queryFn: () => api.getActiveConnections(2000, Number(closedLimit ?? DEFAULT_CLOSED_LIMIT), false, clientFilterParam),
    refetchInterval: REFRESH_SECONDS * 1000,
    placeholderData: keepPreviousData,
  });

  // Real client roster (same source the Clients page uses) so filter/row icons match exactly.
  const { data: clientsList } = useQuery({
    queryKey: ['clients'],
    queryFn: () => api.getClients(),
    staleTime: 30 * 1000,
  });
  const clientLookup = useMemo(() => buildClientLookup(clientsList), [clientsList]);

  // A flow can be reported before its client row exists server-side, which leaves the name blank
  // until the next poll. Filling it from the roster keeps the label stable from the first render.
  const connections = useMemo(() => {
    const rows = data ?? [];
    if (rows.every(c => c.clientName)) return rows;
    return rows.map(c => (c.clientName ? c : { ...c, clientName: lookupClient(c, clientLookup)?.name ?? null }));
  }, [data, clientLookup]);

  // Options for the client picker — keyed by MAC so every address of a host shares one entry.
  // The connected roster seeds the list because the payload only carries the selected clients
  // once a filter is active; without it, picking one client would empty the picker.
  const clients = useMemo(() => {
    const map = new Map<string, { label: string; addresses: Set<string>; icon: ReactNode }>();
    for (const c of clientsList ?? []) {
      if (!c.isConnected) continue;
      const addresses = new Set<string>();
      if (c.ipAddress) addresses.add(c.ipAddress);
      for (const ip6 of c.ipv6Address?.split(',').map(s => s.trim()).filter(Boolean) ?? []) addresses.add(ip6);
      map.set(c.macAddress.toUpperCase(), {
        label: c.displayName ?? c.hostname ?? c.macAddress,
        addresses,
        icon: <DeviceIcon icon={c.icon && c.icon !== 'unknown' ? c.icon : guessIcon(c.hostname, c.macVendor)} size={14} />,
      });
    }
    for (const c of connections) {
      const key = clientKey(c);
      let entry = map.get(key);
      if (!entry) {
        const icon = c.isRouterOriginated
          ? <MdiIcon path={mdiRouter} size={14} />
          : <DeviceIcon icon={resolveClientIcon(c, clientLookup)} size={14} />;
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
      if (!map.has(key)) {
        const known = clientLookup.byMac.get(key.toUpperCase()) ?? clientLookup.byIp.get(key);
        options.push({ value: key, label: known?.name ?? key, sublabel: known ? key : undefined });
      }
    }
    return options.sort((a, b) => a.label.localeCompare(b.label, undefined, { numeric: true }));
  }, [connections, clientsList, clientFilter, clientLookup]);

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

  // Widths stay indexed by the full column list so hiding a column keeps its resized width.
  const visibleWidthIndexes = useMemo(
    () => [0, ...columns.map(c => COLUMN_WIDTH_INDEX[c.id])],
    [columns],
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

  const minTableWidth = useMemo(
    () => visibleWidthIndexes.reduce((sum, i) => sum + colWidths[i], 0),
    [visibleWidthIndexes, colWidths],
  );
  const displayWidths = useMemo(() => {
    const flexCount = visibleWidthIndexes.filter(i => FLEX_COLUMNS.includes(i)).length;
    const extra = tableWidth - minTableWidth;
    const share = extra > 0 && flexCount > 0 ? Math.floor(extra / flexCount) : 0;
    return visibleWidthIndexes.map(i => colWidths[i] + (FLEX_COLUMNS.includes(i) ? share : 0));
  }, [visibleWidthIndexes, colWidths, tableWidth, minTableWidth]);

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
        <ColumnPicker
          columns={COLUMNS}
          visible={visibleColumns}
          onChange={next => {
            // Sorting by a column you can no longer see is confusing — fall back to the default.
            if (!next.has(sortKey)) { setSortKey('rate'); setSortDir('desc'); }
            setVisibleColumns(next);
          }}
        />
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
          <SkeletonTable cols={columns.length + 1} rows={12} />
        ) : sorted.length === 0 ? (
          <EmptyState
            icon={<MdiIcon path={mdiSwapHorizontal} size={24} />}
            title={hasFilters ? 'No matching connections' : isFetching ? 'Collecting connections…' : 'No active connections'}
            description={hasFilters
              ? 'No connections match the current filters.'
              : isFetching
                ? 'Waiting for the first router poll to finish — this list fills in on its own.'
                : `Connections appear once a RouterOS router is polled (every ${REFRESH_SECONDS}s).`}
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
                  {columns.map(col => (
                    <SortableHeader
                      key={col.id}
                      label={col.label}
                      sortId={col.id}
                      align={col.align}
                      colIndex={COLUMN_WIDTH_INDEX[col.id]}
                      sortKey={sortKey}
                      sortDir={sortDir}
                      onToggleSort={toggleSort}
                      activeCol={activeCol}
                      onStartResize={startResize}
                    />
                  ))}
                </tr>
              </thead>
              <tbody>
                {sorted.map(c => (
                  <ConnectionRow
                    key={c.id}
                    conn={c}
                    columns={columns}
                    clientLookup={clientLookup}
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

function ConnectionRow({ conn, columns, clientLookup, isClientFiltered, onSelectClient }: {
  conn: ActiveConnectionDto;
  columns: readonly { id: SortKey; label: string; align?: 'right' }[];
  clientLookup: ClientLookup;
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
      {columns.map(col => {
        switch (col.id) {
          case 'client': return (
            <td key={col.id}>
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
                  : <DeviceIcon icon={resolveClientIcon(conn, clientLookup)} size={14} className={styles.rowIcon} />}
                <span className={styles.clientName}>{conn.clientName ?? conn.clientIp}</span>
                {conn.clientName && <span className={styles.subtle}>{conn.clientIp}</span>}
              </button>
            </td>
          );
          case 'destination': return (
            <td key={col.id} title={`${conn.peerIp} · ${conn.countryName ?? 'Unknown country'}`}>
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
              {conn.isOpen && !conn.isActive ? formatSeconds(conn.idleSeconds) : '—'}
            </td>
          );
        }
      })}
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
