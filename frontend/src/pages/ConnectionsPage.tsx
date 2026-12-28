import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { useQuery, keepPreviousData } from '@tanstack/react-query';
import { api, type ActiveConnectionDto } from '../api';
import { Card, EmptyState, SkeletonStatRow, SkeletonTable, NumberStepper, SearchInput, Button, Select, Tabs, StatCard, LoadError } from '../components/ui';
import { MdiIcon } from '../components/MdiIcon';
import { mdiArrowCollapse, mdiArrowExpand, mdiClose, mdiSwapHorizontal } from '@mdi/js';
import { AppIcon, AsnIcon } from '../components/AppIcons';
import { ClientIcon, useClientDirectory, clientDisplayName, type ClientDirectory } from '../components/ClientIcon';
import { compareSortValues, formatBitsPerSec } from '../utils';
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
import { MobileList, MobileSortBar, MobileFilters, FilterPopover } from '../components/MobileList';
import { useIsMobile } from '../hooks/useIsMobile';
import { useTableSort } from '../hooks/useTableSort';
import { advanceTracking, clientKey, clientLabel, fromLiveFindings, initialTracking, isNewFlow, isPublicIp, NEW_FLOW_WINDOW_MS, type Detection, type DetectionSeverity, type TrackingState } from '../components/connections/connectionAnalysis';
import styles from './ConnectionsPage.module.css';
import { ConnectionListRow, ConnectionRow } from '../components/connections/ConnectionRows';
import { type SortKey, clientRef, type RowFlag } from '../components/connections/connectionTable';

/** Fixed auto-refresh interval — the manual refresh button covers the rest. */
const REFRESH_SECONDS = 5;

/** Columns that start ascending when first sorted; the numeric ones start descending. */
const TEXT_SORT_KEYS = new Set<SortKey>(['client', 'destination', 'application', 'asn']);

/** How long a connection stays listed after the router has torn it down. */
const CLOSED_LIMITS = [
  { label: 'Hide', value: '0' },
  { label: '15s', value: '15' },
  { label: '30s', value: '30' },
  { label: '1m', value: '60' },
  { label: '5m', value: '300' },
];

const DEFAULT_CLOSED_LIMIT = '30';

const DIRECTION_LABELS = { in: 'Incoming', out: 'Outgoing' };

/** Every column, in display order. */
const COLUMNS: readonly { id: SortKey; label: string; align?: 'right' }[] = [
  { id: 'client', label: 'Client' },
  { id: 'destination', label: 'Remote host' },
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

const COLUMN_WIDTH_INDEX: Record<SortKey, number> = Object.fromEntries(COLUMNS.map((c, i) => [c.id, i])) as Record<SortKey, number>;

const COLUMNS_STORAGE_KEY = 'connections-visible-cols-v1';

// Client, remote host and ASN share any width left over on wide screens
const FLEX_COLUMNS = [0, 1, 6];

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

function destinationLabel(c: ActiveConnectionDto): string {
  return c.domain ?? c.peerIp;
}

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
  { id: 'destination', label: 'Remote host' },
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
  // Desktop: the list fills the window under one row of controls. Its height is fixed, so the page
  // doesn't jump back up when the live list gets shorter.
  const [focusParam, setFocus] = useUrlState<'1'>('focus');
  const focused = focusParam === '1' && !isMobile && view === 'flows';
  const { sortKey, sortDir, toggleSort, setSort } = useTableSort<SortKey>('rate', 'desc', key => (TEXT_SORT_KEYS.has(key) ? 'asc' : 'desc'));
  const [clientFilter, setClientFilter] = useUrlArrayState('client');
  const [destinationFilter, setDestinationFilter] = useUrlState('destination');
  const [protocolFilter, setProtocolFilter] = useUrlArrayState('protocol');
  const [applicationFilter, setApplicationFilter] = useUrlArrayState('application');
  const [srcPortFilter, setSrcPortFilter] = useUrlState('srcPort');
  const [dstPortFilter, setDstPortFilter] = useUrlState('dstPort');
  const [asnFilter, setAsnFilter] = useUrlArrayState('asn');
  const [closedLimit, setClosedLimit] = useUrlState<string>('closed', DEFAULT_CLOSED_LIMIT);
  // On by default: idle and closed flows only show once this is turned off (hideIdle=0)
  const [hideIdleParam, setHideIdle] = useUrlState<'0' | '1'>('hideIdle', '1');
  const hideIdle = hideIdleParam === '1';
  const [countryFilter, setCountryFilter] = useUrlArrayState('country');
  const [directionParam, setDirection] = useUrlState('direction');
  const direction = directionParam === 'in' || directionParam === 'out' ? directionParam : null;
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

  const { data: list, isLoading, isFetching, isPlaceholderData, dataUpdatedAt, error, refetch } = useQuery({
    queryKey: ['connections-active', closedLimit, clientFilterParam],
    queryFn: () => api.getActiveConnections(2000, Number(closedLimit ?? DEFAULT_CLOSED_LIMIT), false, clientFilterParam),
    refetchInterval: paused ? false : REFRESH_SECONDS * 1000,
    refetchOnWindowFocus: !paused,
    placeholderData: keepPreviousData,
  });
  const data = list?.connections;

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
        const name = known && clientDisplayName(known);
        // By address, as a link to a service does: the client may have others, which are not shown
        const oneAddress = name && known.macAddress.toUpperCase() !== key;
        options.push({ value: key, label: oneAddress ? `${name} (${key})` : name ?? key, sublabel: known && !oneAddress ? key : undefined });
      }
    }
    return options.sort((a, b) => a.label.localeCompare(b.label, undefined, { numeric: true }));
  }, [connections, clientsList, clientFilter, clientLookup]);

  /** The clients the filter includes, also those it names by one of their addresses. */
  const filteredClients = useMemo(
    () => new Set([...clientFilter, ...connections.filter(c => clientFilter.has(c.clientIp)).map(clientKey)]),
    [clientFilter, connections],
  );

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
      if (direction && c.isInbound !== (direction === 'in')) return false;
      if (!protocolOk(c.protocol)) return false;
      if (!applicationOk(c.application)) return false;
      if (srcPort !== null && !Number.isNaN(srcPort) && c.sourcePort !== srcPort) return false;
      if (dstPort !== null && !Number.isNaN(dstPort) && c.port !== dstPort) return false;
      if (destination && !`${c.domain ?? ''} ${c.peerIp}`.toLowerCase().includes(destination)) return false;
      if (!asnOk(c.asName)) return false;
      // Links from the Security page name one address of a client
      if (!clientOk(clientKey(c)) && !clientFilter.has(c.clientIp)) return false;
      if (!countryOk(c.countryCode)) return false;
      if (onlyNew && !isNewFlow(tracking, c.id, now)) return false;
      if (onlyFlagged && !flagsById.has(c.id)) return false;
      return true;
    });
  }, [connections, clientFilter, destinationFilter, protocolFilter, applicationFilter, srcPortFilter, dstPortFilter, asnFilter, countryFilter, direction, hideIdle, onlyNew, onlyFlagged, tracking, now, flagsById]);

  const sorted = useMemo(
    () => [...filtered].sort((a, b) => compareSortValues(getSortValue(a, sortKey), getSortValue(b, sortKey), sortDir)),
    [filtered, sortKey, sortDir],
  );

  const totals = useMemo(() => ({
    clients: new Set(filtered.map(clientKey)).size,
    connections: filtered.reduce((sum, c) => sum + c.connectionCount, 0),
    rxRate: filtered.reduce((sum, c) => sum + c.rxRate, 0),
    txRate: filtered.reduce((sum, c) => sum + c.txRate, 0),
  }), [filtered]);

  // Only transferring is on by default, so the empty state looks at the other filters on their own
  const hasOtherFilters = clientFilter.size > 0 || !!destinationFilter || protocolFilter.size > 0 || applicationFilter.size > 0 || !!srcPortFilter || !!dstPortFilter || asnFilter.size > 0 || countryFilter.size > 0 || !!direction || !!onlyNew || !!onlyFlagged;
  const hasFilters = hasOtherFilters || hideIdle;
  const onlyIdleHidden = !hasOtherFilters && hideIdle && connections.length > 0;

  // Several filters change at once here, so they go through one URL update — separate setters
  // each start from the same stale query string and only the last one would stick.
  const setUrlState = useSetUrlState();
  const CLEARED_FILTERS = {
    client: null, destination: null, protocol: null, application: null, srcPort: null,
    dstPort: null, asn: null, country: null, direction: null, new: null, flagged: null,
    // Clearing shows everything, idle and closed flows included (the default only shows transferring ones)
    hideIdle: '0',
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
    !!direction && { label: `Direction: ${DIRECTION_LABELS[direction]}`, clear: () => setDirection(null) },
    hideIdle && { label: 'Only transferring', clear: () => setHideIdle('0') },
    !!onlyNew && { label: 'Only new', clear: () => setOnlyNew(null) },
    !!onlyFlagged && { label: 'Only flagged', clear: () => setOnlyFlagged(null) },
  ].filter((x): x is { label: string; clear: () => void } => !!x);

  // Includes the value, or takes it out again; an excluded value becomes included
  function toggleIn(current: Set<string>, value: string, set: (next: Set<string>) => void) {
    set(withFilterState(current, value, current.has(value) ? 'none' : 'include'));
  }

  function toggleClient(key: string) {
    if (!filteredClients.has(key)) return toggleIn(clientFilter, key, setClientFilter);
    const addresses = connections.filter(c => clientKey(c) === key).map(c => c.clientIp);
    setClientFilter([key, ...addresses].reduce((next, v) => next.has(v) ? withFilterState(next, v, 'none') : next, clientFilter));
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
    'connections-cols-v6',
    [300, 300, 170, 70, 80, 80, 240, 70, 110, 110, 110, 110, 100],
  );

  // Widths stay indexed by the full column list so hiding a column keeps its resized width.
  const visibleWidthIndexes = useMemo(
    () => columns.map(c => COLUMN_WIDTH_INDEX[c.id]),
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
      Direction
      <Select size="small" className={styles.filterSelect} value={direction ?? ''} onChange={e => setDirection(e.target.value || null)}>
        <option value="">All</option>
        <option value="in">{DIRECTION_LABELS.in}</option>
        <option value="out">{DIRECTION_LABELS.out}</option>
      </Select>
    </label>
    <label className={styles.idleLabel}>
      Keep closed
      <Select size="small" className={styles.filterSelect} value={closedLimit ?? DEFAULT_CLOSED_LIMIT} onChange={e => setClosedLimit(e.target.value)}>
        {CLOSED_LIMITS.map(o => <option key={o.value} value={o.value}>{o.label}</option>)}
      </Select>
    </label>
    <label className={styles.idleLabel}>
      <input type="checkbox" checked={hideIdle} onChange={e => setHideIdle(e.target.checked ? '1' : '0')} />
      Only transferring
    </label>
    <label className={styles.idleLabel} title="Pairs of client and remote host that appeared in the last minute">
      <input type="checkbox" checked={!!onlyNew} onChange={e => setOnlyNew(e.target.checked ? '1' : null)} />
      Only new
    </label>
    <label className={styles.idleLabel} title="Flows that triggered a detection">
      <input type="checkbox" checked={!!onlyFlagged} onChange={e => setOnlyFlagged(e.target.checked ? '1' : null)} />
      Only flagged
    </label>
  </>;

  const secondaryFilterCount = [protocolFilter.size > 0, !!srcPortFilter, !!dstPortFilter, asnFilter.size > 0, countryFilter.size > 0, !!direction, hideIdle, !!onlyNew, !!onlyFlagged].filter(Boolean).length;

  const destinationSearch = (
    <SearchInput
      className={styles.destinationInput}
      placeholder="Remote IP or host"
      value={destinationFilter ?? ''}
      onChange={v => setDestinationFilter(v || null)}
    />
  );

  const liveControls = <>
    <ExternalTrafficToggle value={externalOnly} onChange={setExternalOnly} />
    <LivePauseButton paused={paused} queryKeys={['connections-active', 'ids-live']} />
  </>;

  return (
    <div className={`${styles.page} ${focused ? styles.focused : ''}`} data-list-focus={focused || undefined}>
      {focused ? <h1 className="sr-only">Connections</h1> : (
      <PageHeader
        title="Connections"
        icon={mdiSwapHorizontal}
        subtitle={paused ? 'Live updates paused' : `Live connection tracking · updated every ${REFRESH_SECONDS}s`}
      >
        {liveControls}
        <RefreshButton queryKeys={['connections-active']} />
      </PageHeader>
      )}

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
          {focused && liveControls}
          {view === 'flows' && <>
            <ColumnPicker
              columns={COLUMNS}
              visible={visibleColumns}
              onChange={next => {
                // Sorting by a column you can no longer see is confusing — fall back to the default.
                if (!next.has(sortKey)) setSort('rate', 'desc');
                setVisibleColumns(next);
              }}
            />
            <Button
              variant="secondary"
              size="small"
              title={focused ? 'Show the page header, totals and tabs again' : 'Fill the window with the list'}
              onClick={() => setFocus(focused ? null : '1')}
            >
              <MdiIcon path={focused ? mdiArrowCollapse : mdiArrowExpand} size={14} /> {focused ? 'Exit focus' : 'Focus list'}
            </Button>
          </>}
        </>}
      </div>

      {isMobile && activeFilterChips.length > 0 && (
        <div className={styles.activeChips}>
          {activeFilterChips.map(chip => (
            <button key={chip.label} type="button" className={styles.activeChip} onClick={chip.clear} aria-label={`Remove filter ${chip.label}`}>
              <span>{chip.label}</span>
              <MdiIcon path={mdiClose} size={14} />
            </button>
          ))}
        </div>
      )}

      {!!list?.unlisted && (
        <p className={styles.limitNote}>
          {list.unlisted === 1 ? "1 more open flow isn't listed" : `${list.unlisted.toLocaleString()} more open flows aren't listed`} because the list holds up to 2,000. Idle flows are left out first, and the totals don't include them.
        </p>
      )}

      {!focused && isLoading && <SkeletonStatRow count={5} className={`${styles.stats} stat-strip`} />}
      {!focused && !isLoading && !(error && !data) && (
      <div className={`${styles.stats} stat-strip`}>
        <StatCard label="Connections" value={totals.connections.toLocaleString()} />
        <StatCard label="Flows" value={sorted.length.toLocaleString()} />
        <StatCard label="Clients" value={totals.clients.toLocaleString()} />
        <StatCard label="Download" value={<span className={styles.download}>{formatBitsPerSec(totals.rxRate)}</span>} />
        <StatCard label="Upload" value={<span className={styles.upload}>{formatBitsPerSec(totals.txRate)}</span>} />
      </div>
      )}

      {!isMobile && !focused && (
        <Tabs
          value={view}
          onChange={setView}
          items={[
            { id: 'flows', label: 'Flows', count: data ? sorted.length : undefined },
            { id: 'insights', label: 'Insights', count: data ? detections.length : undefined, tone: detections.some(d => d.severity === 'critical') ? 'error' : undefined },
          ]}
        />
      )}

      {!isLoading && data && (isMobile || view === 'insights') && (
      <ConnectionInsights
        alwaysOpen={!isMobile}
        rows={filtered}
        history={tracking.history}
        detections={detections}
        newFlowCount={newFlowCount}
        trendScope={`${clientFilterParam.length === 0 ? 'all clients' : clientFilterParam.length === 1 ? '1 client' : `${clientFilterParam.length} clients`}${externalOnly ? ', internet only' : ''}`}
        selected={{ applications: applicationFilter, clients: filteredClients, countries: countryFilter, asns: asnFilter }}
        onToggleApplication={app => toggleIn(applicationFilter, app, setApplicationFilter)}
        onToggleClient={toggleClient}
        onToggleCountry={code => toggleIn(countryFilter, code, setCountryFilter)}
        onToggleAsn={asn => toggleIn(asnFilter, asn, setAsnFilter)}
        onSelectDetection={selectDetection}
      />
      )}

      {view === 'insights' && !isMobile && error && !data && (
        <Card><LoadError what="connections" error={error} onRetry={() => void refetch()} /></Card>
      )}

      {view === 'flows' && (
      <div ref={tableRef} className={styles.tableAnchor}>
      <Card className={focused ? styles.focusedCard : undefined}>
        {isLoading ? (
          <SkeletonTable cols={columns.length} rows={12} />
        ) : error && !data ? (
          <LoadError what="connections" error={error} onRetry={() => void refetch()} />
        ) : sorted.length === 0 ? (
          <EmptyState
            icon={<MdiIcon path={mdiSwapHorizontal} size={24} />}
            title={hasOtherFilters ? 'No matching connections' : onlyIdleHidden ? 'Nothing transferring' : externalOnly && (data?.length ?? 0) > 0 ? 'No internet connections' : isFetching ? 'Collecting connections…' : 'No active connections'}
            description={hasOtherFilters
              ? 'No connections match the current filters.'
              : onlyIdleHidden
                ? 'No connection is transferring right now. Turn off Only transferring to see idle and closed connections.'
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
                    isClientFiltered={filteredClients.has(clientKey(c))}
                    isNew={isNewFlow(tracking, c.id, now)}
                    flag={flagsById.get(c.id)}
                    onSelectClient={toggleClient}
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
