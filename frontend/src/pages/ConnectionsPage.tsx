import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { useQuery, keepPreviousData } from '@tanstack/react-query';
import { Link } from 'react-router';
import { api, type ActiveConnectionDto, type ClassificationExplainDto } from '../api';
import { Card, EmptyState, SkeletonTable, NumberStepper, SearchInput, Button, Select, Tabs, StatCard } from '../components/ui';
import { MdiIcon } from '../components/MdiIcon';
import { mdiSwapHorizontal, mdiArrowDown, mdiArrowUp, mdiEarth, mdiFlagOffOutline, mdiBug, mdiAlert, mdiAlertOctagon, mdiInformationOutline, mdiClose } from '@mdi/js';
import { AppIcon, FaviconImg, AsnIcon, isProtocolIcon } from '../components/AppIcons';
import { ClientIcon, useClientDirectory, clientDisplayName, type ClientDirectory, type ClientRef } from '../components/ClientIcon';
import { formatBytes, formatBitsPerSec, formatDuration, buildFaviconDomains, asnToFaviconDomain } from '../utils';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { LivePauseButton } from '../components/LivePauseButton';
import { useLivePaused } from '../hooks/useLivePause';
import { ExternalTrafficToggle, useExternalOnly } from '../components/TimeRangeSelector';
import { SortableHeader } from '../components/SortableHeader';
import { FilterCombobox, type FilterComboboxOption } from '../components/FilterCombobox';
import { filterMatcher, includedValues, mentionedValues, withFilterState } from '../components/filterSet';
import { ColumnPicker } from '../components/ColumnPicker';
import { useResizableColumns } from '../hooks/useResizableColumns';
import { useUrlState, useUrlArrayState, useSetUrlState } from '../hooks/useUrlState';
import { ConnectionInsights } from '../components/connections/ConnectionInsights';
import { MobileList, MobileListRow, MobileSortBar, MobileFilters, FilterPopover, Facts } from '../components/MobileList';
import { useIsMobile } from '../hooks/useIsMobile';
import {
  advanceTracking,
  clientKey,
  clientLabel,
  fromLiveFindings,
  initialTracking,
  isNewFlow,
  isPublicIp,
  NEW_FLOW_WINDOW_MS,
  type Detection,
  type DetectionSeverity,
  type TrackingState,
} from '../components/connections/connectionAnalysis';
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

type ClientLookup = ClientDirectory;

/**
 * Internet traffic: the peer has a public address that is not one of our own clients. The second
 * check matters for IPv6, where LAN hosts carry global addresses and talk to each other over them.
 */
function isExternal(conn: ActiveConnectionDto, map: ClientLookup): boolean {
  return isPublicIp(conn.peerIp) && !map.hasIp(conn.peerIp);
}

/** Everything a flow knows about its client, for ClientIcon and the directory lookup. */
function clientRef(conn: ActiveConnectionDto): ClientRef {
  return { mac: conn.clientMac, ip: conn.clientIp, hostname: conn.clientName, icon: conn.clientIcon };
}

function destinationLabel(c: ActiveConnectionDto): string {
  return c.domain ?? c.peerIp;
}

type RowFlag = { severity: DetectionSeverity; detections: Detection[] };

const SEVERITY_RANK: Record<DetectionSeverity, number> = { critical: 0, warning: 1, info: 2 };

/**
 * Remembers when each flow first appeared and keeps a rolling history of totals, so the page
 * can badge new flows and chart the last few minutes without a server-side time series.
 * Uses the "adjust state while rendering" pattern: a poll is folded in exactly once, on the
 * render that first sees it. Placeholder data (the previous filter's rows) is skipped so a
 * filter change doesn't mark every row of the new selection as new.
 */
function useConnectionTracking(
  data: ActiveConnectionDto[] | undefined,
  isPlaceholder: boolean,
  resetKey: string,
  updatedAt: number,
): TrackingState {
  const [state, setState] = useState<TrackingState>(() => initialTracking(resetKey));
  if (data && !isPlaceholder && (data !== state.data || resetKey !== state.resetKey)) {
    const next = advanceTracking(state, data, resetKey, updatedAt);
    setState(next);
    return next;
  }
  return state;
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

const MOBILE_SORT_OPTIONS: readonly { id: SortKey; label: string }[] = [
  { id: 'rate', label: 'Rate' },
  { id: 'totalBytes', label: 'Total' },
  { id: 'rxBytes', label: 'Download' },
  { id: 'txBytes', label: 'Upload' },
  { id: 'connections', label: 'Connections' },
  { id: 'idle', label: 'Idle' },
  { id: 'client', label: 'Client' },
  { id: 'destination', label: 'Destination' },
  { id: 'application', label: 'Application' },
];

/** "App: Netflix", "App: not DNS"; with several values "3 apps", "not 2 apps" or "3 apps, not 2". */
function chipLabel(name: string, filter: Set<string>, plural: string, display: (value: string) => string = v => v): string {
  const included = includedValues(filter);
  const excludedCount = filter.size - included.length;
  if (filter.size === 1) return `${name}: ${excludedCount ? 'not ' : ''}${display(mentionedValues(filter)[0])}`;
  if (excludedCount === 0) return `${included.length} ${plural}`;
  if (included.length === 0) return `not ${excludedCount} ${plural}`;
  return `${included.length} ${plural}, not ${excludedCount}`;
}

export function ConnectionsPage() {
  const isMobile = useIsMobile();
  const paused = useLivePaused();
  // Desktop: the flow table and the insights are separate tabs, so the table isn't buried under the charts
  const [viewParam, setView] = useUrlState<'flows' | 'insights'>('view', 'flows');
  const view = isMobile ? 'flows' : viewParam ?? 'flows';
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
  const [countryFilter, setCountryFilter] = useUrlArrayState('country');
  const [onlyNew, setOnlyNew] = useUrlState<string>('new');
  const [onlyFlagged, setOnlyFlagged] = useUrlState<string>('flagged');
  const [visibleColumns, setVisibleColumns] = useState<Set<SortKey>>(loadVisibleColumns);
  // Shared with the Traffic, Clients and Map pages, and remembered like there
  const [externalOnly, setExternalOnly] = useExternalOnly();

  useEffect(() => {
    try { localStorage.setItem(COLUMNS_STORAGE_KEY, JSON.stringify([...visibleColumns])); } catch { /* ignore */ }
  }, [visibleColumns]);

  const columns = useMemo(() => COLUMNS.filter(c => visibleColumns.has(c.id)), [visibleColumns]);

  // Sent to the server so the result cap is applied *after* the client filter — otherwise a
  // quiet host's flows can fall outside the cap and the table looks empty until the next poll.
  // Only included clients narrow the server's query; excluded ones are dropped from what it returns
  const clientFilterParam = useMemo(() => includedValues(clientFilter).sort(), [clientFilter]);

  const { data, isLoading, isFetching, isPlaceholderData, dataUpdatedAt } = useQuery({
    queryKey: ['connections-active', closedLimit, clientFilterParam],
    queryFn: () => api.getActiveConnections(2000, Number(closedLimit ?? DEFAULT_CLOSED_LIMIT), false, clientFilterParam),
    refetchInterval: paused ? false : REFRESH_SECONDS * 1000,
    refetchOnWindowFocus: !paused,
    placeholderData: keepPreviousData,
  });

  // Real client roster (same source the Clients page uses) so filter/row icons match exactly.
  const clientLookup = useClientDirectory();
  const clientsList = clientLookup.clients;

  // External Only scopes the whole page — table, insights and trends — like on the other pages
  const scopedData = useMemo(
    () => (externalOnly && data ? data.filter(c => isExternal(c, clientLookup)) : data),
    [data, externalOnly, clientLookup],
  );

  // Changing the client filter or the scope swaps the row set, so "new" and the trend restart from scratch
  const tracking = useConnectionTracking(scopedData, isPlaceholderData, `${clientFilterParam.join(',')}|${externalOnly ? 'ext' : 'all'}`, dataUpdatedAt);
  const now = dataUpdatedAt;
  const newFlowCount = useMemo(
    () => tracking.history.filter(h => now - h.t < NEW_FLOW_WINDOW_MS).reduce((s, h) => s + h.newFlows, 0),
    [tracking.history, now],
  );

  // A flow can be reported before its client row exists server-side, which leaves the name blank
  // until the next poll. Filling it from the roster keeps the label stable from the first render.
  const connections = useMemo(() => {
    const rows = scopedData ?? [];
    if (rows.every(c => c.clientName)) return rows;
    return rows.map(c => {
      if (c.clientName) return c;
      const known = clientLookup.find(clientRef(c));
      return { ...c, clientName: known ? clientDisplayName(known) : null };
    });
  }, [scopedData, clientLookup]);

  // Detections come from the backend IDS, which sees the router's whole connection table rather
  // than this capped slice. Narrowing the table never hides one — clicking one is how you narrow it.
  const { data: liveFindings } = useQuery({
    queryKey: ['ids-live'],
    queryFn: () => api.getIdsLive(),
    refetchInterval: paused ? false : REFRESH_SECONDS * 1000,
    refetchOnWindowFocus: !paused,
    placeholderData: keepPreviousData,
  });
  const detections = useMemo(() => fromLiveFindings(liveFindings ?? []), [liveFindings]);
  const flagsById = useMemo(() => {
    const map = new Map<string, RowFlag>();
    for (const d of detections) {
      for (const id of d.flowIds) {
        const flag = map.get(id);
        if (!flag) map.set(id, { severity: d.severity, detections: [d] });
        else {
          if (SEVERITY_RANK[d.severity] < SEVERITY_RANK[flag.severity]) flag.severity = d.severity;
          flag.detections.push(d);
        }
      }
    }
    return map;
  }, [detections]);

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
        label: clientDisplayName(c),
        addresses,
        icon: <ClientIcon client={c} size={14} />,
      });
    }
    for (const c of connections) {
      const key = clientKey(c);
      let entry = map.get(key);
      if (!entry) {
        const icon = <ClientIcon {...clientRef(c)} router={c.isRouterOriginated} size={14} />;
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
    for (const key of mentionedValues(clientFilter)) {
      if (!map.has(key)) {
        const known = clientLookup.find({ mac: key, ip: key });
        options.push({ value: key, label: known ? clientDisplayName(known) : key, sublabel: known ? key : undefined });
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

  const countries = useMemo(() => {
    const map = new Map<string, string>();
    for (const c of connections) {
      if (c.countryCode && !map.has(c.countryCode)) map.set(c.countryCode, c.countryName ?? c.countryCode);
    }
    for (const code of mentionedValues(countryFilter)) if (!map.has(code)) map.set(code, code);
    return [...map]
      .sort(([, a], [, b]) => a.localeCompare(b))
      .map(([code, name]) => ({
        value: code,
        label: name,
        sublabel: code,
        icon: <img src={`https://flagcdn.com/w20/${code.toLowerCase()}.png`} alt="" width={16} height={11} loading="lazy" />,
      }));
  }, [connections, countryFilter]);

  const filtered = useMemo(() => {
    const srcPort = srcPortFilter ? Number(srcPortFilter) : null;
    const dstPort = dstPortFilter ? Number(dstPortFilter) : null;
    const destination = destinationFilter?.trim().toLowerCase();
    const protocolOk = filterMatcher(protocolFilter);
    const applicationOk = filterMatcher(applicationFilter);
    const asnOk = filterMatcher(asnFilter);
    const clientOk = filterMatcher(clientFilter);
    const countryOk = filterMatcher(countryFilter);
    return connections.filter(c => {
      if (hideIdle && !c.isActive) return false;
      if (!protocolOk(c.protocol)) return false;
      if (!applicationOk(c.application)) return false;
      if (srcPort !== null && !Number.isNaN(srcPort) && c.sourcePort !== srcPort) return false;
      if (dstPort !== null && !Number.isNaN(dstPort) && c.port !== dstPort) return false;
      if (destination && !`${c.domain ?? ''} ${c.peerIp}`.toLowerCase().includes(destination)) return false;
      if (!asnOk(c.asName)) return false;
      if (!clientOk(clientKey(c))) return false;
      if (!countryOk(c.countryCode)) return false;
      if (onlyNew && !isNewFlow(tracking, c.id, now)) return false;
      if (onlyFlagged && !flagsById.has(c.id)) return false;
      return true;
    });
  }, [connections, clientFilter, destinationFilter, protocolFilter, applicationFilter, srcPortFilter, dstPortFilter, asnFilter, countryFilter, hideIdle, onlyNew, onlyFlagged, tracking, now, flagsById]);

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

  const hasFilters = clientFilter.size > 0 || !!destinationFilter || protocolFilter.size > 0 || applicationFilter.size > 0 || !!srcPortFilter || !!dstPortFilter || asnFilter.size > 0 || countryFilter.size > 0 || !!hideIdle || !!onlyNew || !!onlyFlagged;

  // Several filters change at once here, so they go through one URL update — separate setters
  // each start from the same stale query string and only the last one would stick.
  const setUrlState = useSetUrlState();
  const CLEARED_FILTERS = {
    client: null, destination: null, protocol: null, application: null, srcPort: null,
    dstPort: null, asn: null, country: null, hideIdle: null, new: null, flagged: null,
  };

  function clearFilters() {
    setUrlState(CLEARED_FILTERS);
  }

  // Mobile: the filters live in a sheet, so the active ones are listed as chips that clear them
  const activeFilterChips: { label: string; clear: () => void }[] = [
    clientFilter.size > 0 && { label: chipLabel('Client', clientFilter, 'clients', v => clients.find(o => o.value === v)?.label ?? v), clear: () => setClientFilter(new Set()) },
    protocolFilter.size > 0 && { label: chipLabel('Protocol', protocolFilter, 'protocols'), clear: () => setProtocolFilter(new Set()) },
    applicationFilter.size > 0 && { label: chipLabel('App', applicationFilter, 'apps'), clear: () => setApplicationFilter(new Set()) },
    !!srcPortFilter && { label: `Src port ${srcPortFilter}`, clear: () => setSrcPortFilter(null) },
    !!dstPortFilter && { label: `Dst port ${dstPortFilter}`, clear: () => setDstPortFilter(null) },
    asnFilter.size > 0 && { label: chipLabel('ASN', asnFilter, 'ASNs'), clear: () => setAsnFilter(new Set()) },
    countryFilter.size > 0 && { label: chipLabel('Country', countryFilter, 'countries', v => countries.find(o => o.value === v)?.label ?? v), clear: () => setCountryFilter(new Set()) },
    !!hideIdle && { label: 'Only transferring', clear: () => setHideIdle(null) },
    !!onlyNew && { label: 'Only new', clear: () => setOnlyNew(null) },
    !!onlyFlagged && { label: 'Only flagged', clear: () => setOnlyFlagged(null) },
  ].filter((x): x is { label: string; clear: () => void } => !!x);

  // Includes the value, or takes it out again; an excluded value becomes included
  function toggleIn(current: Set<string>, value: string, set: (next: Set<string>) => void) {
    set(withFilterState(current, value, current.has(value) ? 'none' : 'include'));
  }

  const tableRef = useRef<HTMLDivElement>(null);

  function selectDetection(d: Detection) {
    // A detection describes one specific situation, so it replaces the current filters
    setUrlState({
      ...CLEARED_FILTERS,
      view: null,
      client: d.filter.client ?? null,
      dstPort: d.filter.dstPort !== undefined ? String(d.filter.dstPort) : null,
      destination: d.filter.destination ?? null,
    });
    tableRef.current?.scrollIntoView({ behavior: 'smooth', block: 'start' });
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

  const primaryFilters = <>
    <FilterCombobox allowExclude label="Clients" options={clients} selected={clientFilter} onChange={setClientFilter} />
    <FilterCombobox allowExclude label="Applications" options={applications} selected={applicationFilter} onChange={setApplicationFilter} />
  </>;

  const secondaryFilters = <>
    <FilterCombobox allowExclude label="Protocols" options={protocols} selected={protocolFilter} onChange={setProtocolFilter} />
    <NumberStepper
      className={styles.portStepper}
      size="small"
      min={0}
      max={65535}
      placeholder="Src port"
      value={srcPortFilter ? Number(srcPortFilter) : ''}
      onChange={v => setSrcPortFilter(v === '' ? null : String(v))}
      aria-label="Source port"
    />
    <NumberStepper
      className={styles.portStepper}
      size="small"
      min={0}
      max={65535}
      placeholder="Dst port"
      value={dstPortFilter ? Number(dstPortFilter) : ''}
      onChange={v => setDstPortFilter(v === '' ? null : String(v))}
      aria-label="Destination port"
    />
    <FilterCombobox allowExclude label="ASN" options={asns} selected={asnFilter} onChange={setAsnFilter} />
    <FilterCombobox allowExclude label="Countries" options={countries} selected={countryFilter} onChange={setCountryFilter} />
    <label className={styles.idleLabel}>
      Keep closed
      <Select size="small" className={styles.filterSelect} value={closedLimit ?? DEFAULT_CLOSED_LIMIT} onChange={e => setClosedLimit(e.target.value)}>
        {CLOSED_LIMITS.map(o => <option key={o.value} value={o.value}>{o.label}</option>)}
      </Select>
    </label>
    <label className={styles.idleLabel}>
      <input type="checkbox" checked={!!hideIdle} onChange={e => setHideIdle(e.target.checked ? '1' : null)} />
      Only transferring
    </label>
    <label className={styles.idleLabel} title="Client → destination pairs that appeared in the last minute">
      <input type="checkbox" checked={!!onlyNew} onChange={e => setOnlyNew(e.target.checked ? '1' : null)} />
      Only new
    </label>
    <label className={styles.idleLabel} title="Flows that triggered a detection">
      <input type="checkbox" checked={!!onlyFlagged} onChange={e => setOnlyFlagged(e.target.checked ? '1' : null)} />
      Only flagged
    </label>
  </>;

  const secondaryFilterCount = [protocolFilter.size > 0, !!srcPortFilter, !!dstPortFilter, asnFilter.size > 0, countryFilter.size > 0, !!hideIdle, !!onlyNew, !!onlyFlagged].filter(Boolean).length;

  const destinationSearch = (
    <SearchInput
      className={styles.destinationInput}
      placeholder="Destination IP or host"
      value={destinationFilter ?? ''}
      onChange={v => setDestinationFilter(v || null)}
    />
  );

  return (
    <div className={styles.page}>
      <PageHeader
        title="Connections"
        icon={mdiSwapHorizontal}
        subtitle={paused ? 'Live updates paused' : `Live connection tracking · updated every ${REFRESH_SECONDS}s`}
      >
        <ExternalTrafficToggle value={externalOnly} onChange={setExternalOnly} />
        <LivePauseButton paused={paused} queryKeys={['connections-active', 'ids-live']} />
        <RefreshButton queryKeys={['connections-active']} />
      </PageHeader>

      <div className={styles.filters}>
        {isMobile ? <>
          {destinationSearch}
          <MobileFilters count={activeFilterChips.length} onReset={clearFilters}>
            {primaryFilters}
            {secondaryFilters}
          </MobileFilters>
        </> : <>
          {primaryFilters}
          {destinationSearch}
          <FilterPopover count={secondaryFilterCount}>{secondaryFilters}</FilterPopover>
          {hasFilters && <Button variant="secondary" size="small" onClick={clearFilters}>Clear filters</Button>}
          <span className={styles.filtersSpacer} />
          {view === 'flows' && (
            <ColumnPicker
              columns={COLUMNS}
              visible={visibleColumns}
              onChange={next => {
                // Sorting by a column you can no longer see is confusing — fall back to the default.
                if (!next.has(sortKey)) { setSortKey('rate'); setSortDir('desc'); }
                setVisibleColumns(next);
              }}
            />
          )}
        </>}
      </div>

      {activeFilterChips.length > 0 && (
        <div className={styles.activeChips}>
          {activeFilterChips.map(chip => (
            <button key={chip.label} type="button" className={styles.activeChip} onClick={chip.clear} aria-label={`Remove filter ${chip.label}`}>
              <span>{chip.label}</span>
              <MdiIcon path={mdiClose} size={14} />
            </button>
          ))}
        </div>
      )}

      <div className={`${styles.stats} stat-strip`}>
        <StatCard label="Connections" value={totals.connections.toLocaleString()} />
        <StatCard label="Flows" value={sorted.length.toLocaleString()} />
        <StatCard label="Clients" value={totals.clients.toLocaleString()} />
        <StatCard label="Download" value={<span className={styles.download}>{formatBitsPerSec(totals.rxRate)}</span>} />
        <StatCard label="Upload" value={<span className={styles.upload}>{formatBitsPerSec(totals.txRate)}</span>} />
      </div>

      {!isMobile && (
        <Tabs
          value={view}
          onChange={setView}
          items={[
            { id: 'flows', label: 'Flows', count: sorted.length },
            { id: 'insights', label: 'Insights', count: detections.length, tone: detections.some(d => d.severity === 'critical') ? 'error' : undefined },
          ]}
        />
      )}

      {!isLoading && (isMobile || view === 'insights') && (
      <ConnectionInsights
        alwaysOpen={!isMobile}
        rows={filtered}
        history={tracking.history}
        detections={detections}
        newFlowCount={newFlowCount}
        trendScope={`${clientFilterParam.length === 0 ? 'all clients' : clientFilterParam.length === 1 ? '1 client' : `${clientFilterParam.length} clients`}${externalOnly ? ', internet only' : ''}`}
        selected={{ applications: applicationFilter, clients: clientFilter, countries: countryFilter, asns: asnFilter }}
        onToggleApplication={app => toggleIn(applicationFilter, app, setApplicationFilter)}
        onToggleClient={key => toggleIn(clientFilter, key, setClientFilter)}
        onToggleCountry={code => toggleIn(countryFilter, code, setCountryFilter)}
        onToggleAsn={asn => toggleIn(asnFilter, asn, setAsnFilter)}
        onSelectDetection={selectDetection}
      />
      )}

      {view === 'flows' && (
      <div ref={tableRef} className={styles.tableAnchor}>
      <Card>
        {isLoading ? (
          <SkeletonTable cols={columns.length + 1} rows={12} />
        ) : sorted.length === 0 ? (
          <EmptyState
            icon={<MdiIcon path={mdiSwapHorizontal} size={24} />}
            title={hasFilters ? 'No matching connections' : externalOnly && (data?.length ?? 0) > 0 ? 'No internet connections' : isFetching ? 'Collecting connections…' : 'No active connections'}
            description={hasFilters
              ? 'No connections match the current filters.'
              : externalOnly && (data?.length ?? 0) > 0
                ? 'All current connections are local. Turn off External Only to see them.'
                : isFetching
                ? 'Waiting for the first router poll to finish — this list fills in on its own.'
                : `Connections appear once a RouterOS router is polled (every ${REFRESH_SECONDS}s).`}
          />
        ) : isMobile ? (
          <>
            <MobileSortBar
              summary={`${sorted.length.toLocaleString()} flows`}
              options={MOBILE_SORT_OPTIONS}
              sortKey={sortKey}
              sortDir={sortDir}
              onToggleSort={toggleSort}
            />
            <MobileList label="Connections">
              {sorted.map(c => (
                <ConnectionListRow key={c.id} conn={c} isNew={isNewFlow(tracking, c.id, now)} flag={flagsById.get(c.id)} sortKey={sortKey} />
              ))}
            </MobileList>
          </>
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
                    isClientFiltered={clientFilter.has(clientKey(c))}
                    isNew={isNewFlow(tracking, c.id, now)}
                    flag={flagsById.get(c.id)}
                    onSelectClient={key => toggleIn(clientFilter, key, setClientFilter)}
                  />
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>
      </div>
      )}
    </div>
  );
}

function connectionStatus(conn: ActiveConnectionDto): { className: string; label: string } {
  if (!conn.isOpen) return { className: styles.statusClosed, label: `Closed ${formatDuration(conn.closedSeconds)} ago` };
  return conn.isActive
    ? { className: styles.statusActive, label: 'Transferring' }
    : { className: styles.statusIdle, label: `Open · no traffic for ${formatDuration(conn.idleSeconds)}` };
}

/** Mobile list item: destination, then client · application · protocol and port; rate and volume on the right. */
function ConnectionListRow({ conn, isNew, flag, sortKey }: { conn: ActiveConnectionDto; isNew: boolean; flag: RowFlag | undefined; sortKey: SortKey }) {
  const status = connectionStatus(conn);
  const byVolume = sortKey === 'totalBytes' || sortKey === 'rxBytes' || sortKey === 'txBytes';
  const volume = sortKey === 'rxBytes' ? conn.rxBytes : sortKey === 'txBytes' ? conn.txBytes : conn.rxBytes + conn.txBytes;
  return (
    <MobileListRow
      leading={<>
        <span className={`${styles.statusDot} ${status.className}`} aria-label={status.label} title={status.label} />
        <AppIcon name={conn.application} size={18} />
      </>}
      title={<span className={styles.mobileDest}>
        {conn.countryCode && (
          <img className={styles.flag} src={`https://flagcdn.com/w20/${conn.countryCode.toLowerCase()}.png`} alt={conn.countryCode} width={16} height={11} loading="lazy" />
        )}
        <span className={styles.cellText}>{conn.domain ?? conn.peerIp}</span>
      </span>}
      titleSuffix={<>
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

const FLAG_ICONS: Record<DetectionSeverity, { path: string; className: string }> = {
  critical: { path: mdiAlertOctagon, className: styles.flagCritical },
  warning: { path: mdiAlert, className: styles.flagWarning },
  info: { path: mdiInformationOutline, className: styles.flagInfo },
};

function ConnectionRow({ conn, columns, isClientFiltered, isNew, flag, onSelectClient }: {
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
                <ClientIcon {...clientRef(conn)} router={conn.isRouterOriginated} size={14} className={styles.rowIcon} />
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
  const classifyParams = useMemo(() => ({
    protocol: conn.protocol,
    port: conn.port,
    srcPort: conn.sourcePort,
    ip: conn.peerIp,
    hostname: conn.domain,
    cnameTarget: conn.cnameTarget,
    asName: conn.asName,
    asDomain: conn.asDomain,
  }), [conn.protocol, conn.port, conn.sourcePort, conn.peerIp, conn.domain, conn.cnameTarget, conn.asName, conn.asDomain]);

  const { data, isLoading, isError } = useQuery({
    queryKey: ['classify', classifyParams],
    queryFn: () => api.classifyTraffic(classifyParams),
    enabled: open,
    staleTime: 5 * 60 * 1000,
  });

  if (isLoading) return <div className={styles.classifyLoading}>Classifying…</div>;
  if (isError || !data) return <div className={styles.classifyLoading}>Failed to classify connection</div>;
  return <ClassifyPopoverContent result={data} />;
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
        {result.hostname && result.cnameTarget ? ` via ${result.cnameTarget}` : ''}
        {result.asName ? ` · ${result.asName}` : ''}
      </div>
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
