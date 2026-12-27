import { useState, useMemo, useEffect, useRef, useCallback, type ReactNode } from 'react';
import { useQuery } from '@tanstack/react-query';
import { useAuth } from '../hooks/useAuth';
import { api, type TrafficByClientDto, type TrafficDestinationDto, type TrafficPortBreakdownDto } from '../api';
import { Card, EmptyState, Skeleton, SkeletonChart, SkeletonTable, SearchInput, Tabs, SegmentedControl, LoadError, RowButton } from '../components/ui';
import { PortProtocolBadge } from '../components/PortProtocolBadge';
import { formatBytes, formatShare, compareSortValues, destinationLabel, plural, splitByDirection } from '../utils';
import { isPublicIp } from '../components/connections/connectionAnalysis';
import { getDomainCategory } from '../domainCategories';
import { MdiIcon } from '../components/MdiIcon';
import { mdiPulse, mdiArrowDown, mdiArrowUp, mdiChevronRight, mdiEarth, mdiLocationEnter, mdiAccountMultiple, mdiLan, mdiServerNetwork, mdiMapMarker, mdiSwapVertical } from '@mdi/js';
import { AppIcon, getAppColor, DestinationIcon, useFaviconColors, AsnIcon } from '../components/AppIcons';
import { ClientIcon } from '../components/ClientIcon';
import { TimeRangeSelector, formatTimeRange, ExternalTrafficToggle, useExternalOnly, useTimeRange, pollIntervalFor } from '../components/TimeRangeSelector';
import { TrafficTimeline } from '../components/TrafficTimeline';
import { DetailPanel } from '../components/DetailPanel';
import { MobileList, MobileListRow, MobileSortBar, Facts } from '../components/MobileList';
import { useResizableColumns } from '../hooks/useResizableColumns';
import { useIsMobile } from '../hooks/useIsMobile';
import { SortableHeader } from '../components/SortableHeader';
import { ExportButton } from '../components/ExportButton';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { useUrlState, useDetailSelection } from '../hooks/useUrlState';
import { useTableSort } from '../hooks/useTableSort';
import styles from './TrafficPage.module.css';

/* ------------------------------------------------------------------ */
/*  Packed-bubble cloud layout (no chart library)                      */
/* ------------------------------------------------------------------ */
interface BubbleItem { name: string; total: number; rx: number; tx: number; percentage: number; color: string }
interface PlacedBubble extends BubbleItem { r: number; x: number; y: number }

function packBubbles(items: BubbleItem[], width: number, height: number): PlacedBubble[] {
  if (items.length === 0 || width === 0) return [];
  const sorted = [...items].sort((a, b) => b.total - a.total);
  const logMax = Math.log(sorted[0].total + 1);
  const logMin = Math.log(sorted[sorted.length - 1].total + 1);
  const logRange = logMax - logMin || 1;

  const MIN_R = 22;
  const MAX_R = 68;
  const circles: PlacedBubble[] = sorted.map(item => {
    const t = (Math.log(item.total + 1) - logMin) / logRange;
    return { ...item, r: MIN_R + t * (MAX_R - MIN_R), x: 0, y: 0 };
  });

  const cx = width / 2;
  const cy = height / 2;
  // Stretch spiral horizontally to match container aspect ratio
  const aspect = width / height;
  circles[0].x = cx;
  circles[0].y = cy;

  for (let i = 1; i < circles.length; i++) {
    let placed = false;
    for (let step = 0; step < 3000; step++) {
      const angle = step * 0.2;
      const dist = 4 + step * 0.45;
      const tx = cx + Math.cos(angle) * dist * aspect;
      const ty = cy + Math.sin(angle) * dist;
      let overlaps = false;
      for (let j = 0; j < i; j++) {
        const dx = tx - circles[j].x;
        const dy = ty - circles[j].y;
        const minD = circles[i].r + circles[j].r + 4;
        if (dx * dx + dy * dy < minD * minD) { overlaps = true; break; }
      }
      if (!overlaps) {
        circles[i].x = tx;
        circles[i].y = ty;
        placed = true;
        break;
      }
    }
    if (!placed) {
      const angle = (i / circles.length) * Math.PI * 2;
      circles[i].x = cx + Math.cos(angle) * 200;
      circles[i].y = cy + Math.sin(angle) * 200;
    }
  }

  // Center the whole cluster and scale to fit
  let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
  for (const c of circles) {
    minX = Math.min(minX, c.x - c.r);
    maxX = Math.max(maxX, c.x + c.r);
    minY = Math.min(minY, c.y - c.r);
    maxY = Math.max(maxY, c.y + c.r);
  }
  const clusterW = maxX - minX;
  const clusterH = maxY - minY;
  const pad = 16;
  const scale = Math.min((width - pad * 2) / clusterW, (height - pad * 2) / clusterH, 2.0);
  const offsetX = (width - clusterW * scale) / 2 - minX * scale;
  const offsetY = (height - clusterH * scale) / 2 - minY * scale;
  for (const c of circles) {
    c.x = c.x * scale + offsetX;
    c.y = c.y * scale + offsetY;
    c.r = c.r * scale;
  }
  return circles;
}

const CLOUD_HEIGHT = 460;
const CLOUD_HEIGHT_MOBILE = 280;

type SortKey = 'application' | 'txBytes' | 'rxBytes' | 'totalBytes' | 'percentage';
type AppDetailTab = 'overview' | 'destinations' | 'visitors' | 'clients';

interface AppSummary { txBytes: number; rxBytes: number; totalBytes: number; percentage: number }
interface PortRow { port: number; protocol: string | null; rxBytes: number; txBytes: number; totalBytes: number }

function getSortValue(a: { application: string; txBytes: number; rxBytes: number; totalBytes: number; percentage: number }, key: SortKey): string | number {
  switch (key) {
    case 'application': return a.application.toLowerCase();
    case 'txBytes': return a.txBytes;
    case 'rxBytes': return a.rxBytes;
    case 'totalBytes': return a.totalBytes;
    case 'percentage': return a.percentage;
    default: return 0;
  }
}

const APP_SORT_OPTIONS: readonly { id: SortKey; label: string }[] = [
  { id: 'totalBytes', label: 'Total' },
  { id: 'rxBytes', label: 'Download' },
  { id: 'txBytes', label: 'Upload' },
  { id: 'application', label: 'Name' },
];

export function TrafficPage() {
  const isMobile = useIsMobile();
  const { sortKey, sortDir, toggleSort } = useTableSort<SortKey>('totalBytes', 'desc', key => (key === 'application' ? 'asc' : 'desc'));
  const [selectedApp] = useUrlState('app');
  const detail = useDetailSelection();
  // Selecting a different app resets the detail panel back to its first tab.
  const selectApp = useCallback((app: string | null) => {
    if (app === null) detail.close({ app: null, tab: null });
    else detail.open({ app, tab: null });
  }, [detail]);
  const [detailExpanded, setDetailExpanded] = useState(false);
  // The bubble chart is another view of the same list, so the detail panel stays beside it
  const [appView, setAppView] = useState<'list' | 'bubbles'>('list');
  // ?q= starts a search (links from the command palette); typing then takes over from it
  const [linkedSearch, setLinkedSearch] = useUrlState('q');
  const [search, setSearch] = useState(linkedSearch ?? '');
  const [debouncedSearch, setDebouncedSearch] = useState(linkedSearch ?? '');
  const [prevLinkedSearch, setPrevLinkedSearch] = useState(linkedSearch);
  if (linkedSearch !== prevLinkedSearch) {
    setPrevLinkedSearch(linkedSearch);
    if (linkedSearch) {
      setSearch(linkedSearch);
      setDebouncedSearch(linkedSearch);
    }
  }
  const [hours, setHours] = useTimeRange();
  const [externalOnly, setExternalOnly] = useExternalOnly();

  // Debounce search input (400ms)
  useEffect(() => {
    const timer = setTimeout(() => setDebouncedSearch(search.trim()), 400);
    return () => clearTimeout(timer);
  }, [search]);

  const isSearchMode = debouncedSearch.length >= 2;

  const { data, isLoading, error, refetch } = useQuery({
    queryKey: ['traffic', hours, externalOnly],
    queryFn: () => api.getTrafficApplications(hours, undefined, externalOnly),
    refetchInterval: pollIntervalFor(hours),
  });

  const { data: searchData, isFetching: isSearching } = useQuery({
    queryKey: ['traffic-search', debouncedSearch, hours, externalOnly],
    queryFn: () => api.searchTraffic(debouncedSearch, hours, externalOnly),
    enabled: isSearchMode,
  });

  // Responses carry the app they belong to so a late/cached payload for a previously
  // selected app can never be rendered against the current selection.
  const { data: appClients, error: appClientsError, refetch: refetchAppClients } = useQuery({
    queryKey: ['traffic-app-clients', selectedApp, hours, externalOnly],
    queryFn: async () => ({ app: selectedApp!, rows: await api.getTrafficAppClients(selectedApp!, hours, externalOnly) }),
    enabled: !!selectedApp && !isSearchMode,
    refetchInterval: pollIntervalFor(hours),
  });

  const { data: appDestinations, error: appDestinationsError, refetch: refetchAppDestinations } = useQuery({
    queryKey: ['traffic-app-destinations', selectedApp, hours, externalOnly],
    queryFn: async () => ({ app: selectedApp!, rows: await api.getTrafficAppDestinations(selectedApp!, hours, externalOnly) }),
    enabled: !!selectedApp && !isSearchMode,
    refetchInterval: pollIntervalFor(hours),
  });

  const clientsReady = !!selectedApp && appClients?.app === selectedApp;
  const destinationsReady = !!selectedApp && appDestinations?.app === selectedApp;
  const destinationsError = (!isSearchMode && !destinationsReady && appDestinationsError) || null;
  const clientsError = (!isSearchMode && !clientsReady && appClientsError) || null;

  // In search mode, get destinations/clients from the search response directly
  const searchSelectedApp = useMemo(() => {
    if (!isSearchMode || !searchData || !selectedApp) return null;
    return searchData.applications.find(a => a.application === selectedApp) ?? null;
  }, [isSearchMode, searchData, selectedApp]);

  const sorted = useMemo(() => {
    if (isSearchMode) {
      if (!searchData) return [];
      return [...searchData.applications].sort((a, b) => {
        const av = getSortValue(a, sortKey);
        const bv = getSortValue(b, sortKey);
        return compareSortValues(av, bv, sortDir);
      });
    }
    if (!data) return [];
    return [...data.applications].sort((a, b) => {
      const av = getSortValue(a, sortKey);
      const bv = getSortValue(b, sortKey);
      return compareSortValues(av, bv, sortDir);
    });
  }, [data, searchData, isSearchMode, sortKey, sortDir]);

  // Port breakdown for the selected app (from main data, not search)
  const selectedPortBreakdown = useMemo<TrafficPortBreakdownDto[]>(() => {
    if (!selectedApp || !data) return [];
    const app = data.applications.find(a => a.application === selectedApp);
    return app?.portBreakdown ?? [];
  }, [selectedApp, data]);

  const selectedSummary = useMemo<AppSummary | null>(() => {
    if (!selectedApp) return null;
    const app = isSearchMode
      ? searchSelectedApp
      : data?.applications.find(a => a.application === selectedApp);
    if (!app) return null;
    return { txBytes: app.txBytes, rxBytes: app.rxBytes, totalBytes: app.totalBytes, percentage: app.percentage };
  }, [selectedApp, isSearchMode, searchSelectedApp, data]);

  const selectedDestinations = useMemo<TrafficDestinationDto[]>(
    () => (isSearchMode ? searchSelectedApp?.destinations ?? [] : destinationsReady ? appDestinations!.rows : []),
    [isSearchMode, searchSelectedApp, destinationsReady, appDestinations],
  );

  const selectedClients = useMemo<TrafficByClientDto[]>(
    () => (isSearchMode ? searchSelectedApp?.clients ?? [] : clientsReady ? appClients!.rows : []),
    [isSearchMode, searchSelectedApp, clientsReady, appClients],
  );

  // Ports derived from destinations keep protocol context; fall back to the API breakdown.
  const selectedPorts = useMemo<PortRow[]>(() => {
    const map = new Map<string, PortRow>();
    for (const d of selectedDestinations) {
      if (!d.port) continue;
      const key = `${d.port}:${d.protocol ?? ''}`;
      const row = map.get(key) ?? { port: d.port, protocol: d.protocol, rxBytes: 0, txBytes: 0, totalBytes: 0 };
      row.rxBytes += d.rxBytes;
      row.txBytes += d.txBytes;
      row.totalBytes += d.totalBytes;
      map.set(key, row);
    }
    if (map.size === 0) {
      for (const p of selectedPortBreakdown) {
        map.set(String(p.port), { port: p.port, protocol: null, rxBytes: p.rxBytes, txBytes: p.txBytes, totalBytes: p.totalBytes });
      }
    }
    return [...map.values()].sort((a, b) => b.totalBytes - a.totalBytes).slice(0, 12);
  }, [selectedDestinations, selectedPortBreakdown]);

  const { widths: colWidths, startResize, activeCol } = useResizableColumns('traffic-cols', [280, 130, 130, 130, 70]);

  const obsRef = useRef<ResizeObserver | null>(null);
  const [cloudWidth, setCloudWidth] = useState(0);
  const [hoveredBubble, setHoveredBubble] = useState<string | null>(null);

  const cloudRef = useCallback((node: HTMLDivElement | null) => {
    if (obsRef.current) { obsRef.current.disconnect(); obsRef.current = null; }
    if (node) {
      const obs = new ResizeObserver(entries => {
        for (const e of entries) setCloudWidth(e.contentRect.width);
      });
      obs.observe(node);
      obsRef.current = obs;
    }
  }, []);

  const cloudHeight = isMobile ? CLOUD_HEIGHT_MOBILE : CLOUD_HEIGHT;

  // Extract dominant colors from favicons for apps without hardcoded brand colors
  const appNames = useMemo(() => data?.applications.map(a => a.application) ?? [], [data]);
  const colorVersion = useFaviconColors(appNames);

  const bubbles = useMemo(() => {
    if (!data || cloudWidth === 0) return [];
    const items: BubbleItem[] = data.applications.slice(0, 30).map(a => ({
      name: a.application,
      rx: a.rxBytes,
      tx: a.txBytes,
      total: a.totalBytes,
      percentage: a.percentage,
      color: getAppColor(a.application),
    }));
    return packBubbles(items, cloudWidth, cloudHeight);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [data, cloudWidth, cloudHeight, colorVersion]);

  return (
    <div className={styles.page}>
      <PageHeader title="Traffic" icon={mdiSwapVertical} subtitle="Usage by application">
        <ExternalTrafficToggle value={externalOnly} onChange={setExternalOnly} />
        <TimeRangeSelector value={hours} onChange={setHours} />
        <ExportButton csvUrl={api.exportTrafficCsv(hours)} jsonUrl={api.exportTrafficJson(hours)} />
        <RefreshButton queryKeys={['traffic', 'traffic-search', 'traffic-app-clients', 'traffic-app-destinations', 'traffic-timeline', 'traffic-timeline-talkers']} />
      </PageHeader>

      {isLoading ? (
        <>
          <div className={styles.statsRow}>
            <Card title="Download"><Skeleton width="45%" height={34} /></Card>
            <Card title="Upload"><Skeleton width="45%" height={34} /></Card>
          </div>
          <Card title={`Applications (${formatTimeRange(hours)})`}><SkeletonTable cols={5} rows={7} /></Card>
          <Card title={`Bandwidth Timeline (${formatTimeRange(hours)})`}><SkeletonChart height={240} /></Card>
        </>
      ) : error && !data ? (
        <Card><LoadError what="traffic" error={error} onRetry={() => void refetch()} /></Card>
      ) : !data || data.applications.length === 0 ? (
        <Card>
          <EmptyState icon={<MdiIcon path={mdiPulse} size={24} />} title="No traffic data" description="Traffic analysis will appear once devices are reporting." />
        </Card>
      ) : (
        <>
          <div className={styles.statsRow}>
            <Card title="Download">
              <div className={`${styles.bigStat} ${styles.download}`}><MdiIcon path={mdiArrowDown} size={18} />{formatBytes(data.totalRxBytes)}</div>
            </Card>
            <Card title="Upload">
              <div className={`${styles.bigStat} ${styles.upload}`}><MdiIcon path={mdiArrowUp} size={18} />{formatBytes(data.totalTxBytes)}</div>
            </Card>
          </div>

          <div className={`${styles.splitLayout} ${detailExpanded ? styles.splitExpanded : ''}`}>
            <div className={styles.splitMain}>
              <Card
                title={`Applications (${formatTimeRange(hours)})`}
                actions={
                  <SegmentedControl
                    aria-label="View"
                    value={appView}
                    onChange={setAppView}
                    options={[{ value: 'list', label: 'List' }, { value: 'bubbles', label: 'Bubbles' }]}
                  />
                }
              >
                {appView === 'bubbles' ? (
                <div ref={cloudRef} className={styles.bubbleCloud} style={{ height: cloudHeight }}>
                  {bubbles.map((b) => (
                    <div
                      key={b.name}
                      className={`${styles.bubble} ${selectedApp === b.name ? styles.bubbleSelected : ''}`}
                      style={{
                        left: b.x - b.r,
                        top: b.y - b.r,
                        width: b.r * 2,
                        height: b.r * 2,
                        background: `radial-gradient(circle at 40% 38%, ${b.color}30, ${b.color}0d)`,
                        borderColor: selectedApp === b.name ? '#f0f1f2' : `${b.color}50`,
                        boxShadow: selectedApp === b.name ? `0 0 16px ${b.color}50` : 'none',
                      }}
                      onClick={() => selectApp(selectedApp === b.name ? null : b.name)}
                      onMouseEnter={() => setHoveredBubble(b.name)}
                      onMouseLeave={() => setHoveredBubble(null)}
                    >
                      <AppIcon name={b.name} size={Math.max(16, Math.round(b.r * 0.52))} />
                      {b.r >= 26 && <span className={styles.bubbleName}>{b.name}</span>}
                      {b.r >= 40 && <span className={styles.bubblePercent}>{formatShare(b.percentage, b.total)}</span>}
                    </div>
                  ))}
                  {hoveredBubble && (() => {
                    const b = bubbles.find(b => b.name === hoveredBubble);
                    if (!b) return null;
                    const flipX = b.x + b.r + 180 > cloudWidth;
                    return (
                      <div
                        className={styles.bubbleTooltip}
                        style={{
                          left: flipX ? b.x - b.r - 12 : b.x + b.r + 12,
                          top: b.y - 30,
                          transform: flipX ? 'translateX(-100%)' : undefined,
                        }}
                      >
                        <div className={styles.bubbleTooltipName}>
                          <span className={styles.bubbleTooltipDot} style={{ background: b.color }} />
                          {b.name}
                        </div>
                        <div className={styles.bubbleTooltipRow}>
                          <span className={styles.download}><MdiIcon path={mdiArrowDown} size={10} /> {formatBytes(b.rx)}</span>
                          <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={10} /> {formatBytes(b.tx)}</span>
                        </div>
                        <div className={styles.bubbleTooltipTotal}>{formatBytes(b.total)} total ({formatShare(b.percentage, b.total)})</div>
                      </div>
                    );
                  })()}
                </div>
                ) : <>
                <SearchInput
                  className={styles.searchInput}
                  placeholder="Search by app, domain, IP, ASN, or client…"
                  value={search}
                  onChange={v => { setSearch(v); if (linkedSearch) setLinkedSearch(null); }}
                  loading={isSearching}
                />
                {isMobile ? (
                  <>
                    <MobileSortBar
                      summary={`${sorted.length} apps`}
                      options={APP_SORT_OPTIONS}
                      sortKey={sortKey}
                      sortDir={sortDir}
                      onToggleSort={toggleSort}
                    />
                    <MobileList label="Applications">
                      {sorted.map((a) => (
                        <MobileListRow
                          key={a.application}
                          onClick={() => selectApp(a.application)}
                          leading={<AppIcon name={a.application} size={20} />}
                          title={a.application}
                          subtitle={<Facts items={[
                            <span className={styles.download}><MdiIcon path={mdiArrowDown} size={11} />{formatBytes(a.rxBytes)}</span>,
                            <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={11} />{formatBytes(a.txBytes)}</span>,
                          ]} />}
                          value={formatBytes(a.totalBytes)}
                          subValue={formatShare(a.percentage, a.totalBytes)}
                        />
                      ))}
                    </MobileList>
                  </>
                ) : (
                <div className={styles.tableWrap}>
                  <table className={styles.table} style={{ width: colWidths.reduce((a, b) => a + b, 0), minWidth: '100%' }}>
                    <colgroup>
                      {colWidths.map((w, i) => <col key={i} style={{ width: w }} />)}
                    </colgroup>
                    <thead>
                      <tr>
                        <SortableHeader label="Application" sortId="application" colIndex={0} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                        <SortableHeader label="Download" sortId="rxBytes" align="right" colIndex={1} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                        <SortableHeader label="Upload" sortId="txBytes" align="right" colIndex={2} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                        <SortableHeader label="Total" sortId="totalBytes" align="right" colIndex={3} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                        <SortableHeader label="%" sortId="percentage" align="right" colIndex={4} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} activeCol={activeCol} onStartResize={startResize} />
                      </tr>
                    </thead>
                    <tbody>
                      {sorted.map((a) => (
                        <tr
                          key={a.application}
                          className={`${styles.clickableRow} ${selectedApp === a.application ? styles.activeRow : ''}`}
                          onClick={() => selectApp(selectedApp === a.application ? null : a.application)}
                        >
                          <td title={a.application}>
                            <div className={styles.appName}>
                              <MdiIcon path={mdiChevronRight} size={12} className={`${styles.rowChevron} ${selectedApp === a.application ? styles.rowChevronActive : ''}`} />
                              <AppIcon name={a.application} />
                              <RowButton aria-expanded={selectedApp === a.application} onClick={() => selectApp(selectedApp === a.application ? null : a.application)}>{a.application}</RowButton>
                            </div>
                          </td>
                          <td className={styles.thRight}>
                            <span className={styles.download}><MdiIcon path={mdiArrowDown} size={11} />{formatBytes(a.rxBytes)}</span>
                          </td>
                          <td className={styles.thRight}>
                            <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={11} />{formatBytes(a.txBytes)}</span>
                          </td>
                          <td className={styles.thRight}>{formatBytes(a.totalBytes)}</td>
                          <td className={styles.thRight}>{formatShare(a.percentage, a.totalBytes)}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
                )}
                </>}
              </Card>
            </div>

            {selectedApp && (
              <div className={styles.splitSide}>
                <AppDetailPanel
                  key={selectedApp}
                  appName={selectedApp}
                  summary={selectedSummary}
                  destinations={selectedDestinations}
                  clients={selectedClients}
                  ports={selectedPorts}
                  destinationsLoading={!isSearchMode && !destinationsReady && !destinationsError}
                  clientsLoading={!isSearchMode && !clientsReady && !clientsError}
                  destinationsError={destinationsError && <LoadError what="destinations" error={destinationsError} onRetry={() => void refetchAppDestinations()} />}
                  clientsError={clientsError && <LoadError what="clients" error={clientsError} onRetry={() => void refetchAppClients()} />}
                  hours={hours}
                  expanded={detailExpanded}
                  onToggleExpand={() => setDetailExpanded(e => !e)}
                  onClose={() => { selectApp(null); setDetailExpanded(false); }}
                />
              </div>
            )}
          </div>

          <Card title={`Bandwidth Timeline (${formatTimeRange(hours)})`}>
            <TrafficTimeline hours={hours} externalOnly={externalOnly} />
          </Card>
        </>
      )}
    </div>
  );
}

/* ------------------------------------------------------------------ */
/*  Application detail panel                                           */
/* ------------------------------------------------------------------ */

function clientLabel(c: TrafficByClientDto): string {
  return c.hostname || c.sourceIp;
}

function CountryFlag({ code, size = 16 }: { code: string; size?: number }) {
  return (
    <img
      className={styles.countryFlag}
      src={`https://flagcdn.com/w20/${code.toLowerCase()}.png`}
      alt={code}
      title={code}
      width={size}
      height={Math.round((size / 20) * 14)}
      loading="lazy"
    />
  );
}

function CardSkeletons({ count }: { count: number }) {
  return (
    <div className={styles.destCards}>
      {Array.from({ length: count }, (_, i) => (
        <div key={i} className={styles.destCard}>
          <div className={styles.destCardHeader}>
            <Skeleton width={16} height={16} />
            <div className={styles.destCardName}>
              <Skeleton width="70%" height={12} />
              <Skeleton width="45%" height={9} style={{ marginTop: 4 }} />
            </div>
            <Skeleton width={52} height={12} />
          </div>
          <Skeleton width="100%" height={4} />
          <div className={styles.destCardMetaRow}>
            <Skeleton width={64} height={14} />
            <Skeleton width={44} height={14} />
            <Skeleton width={80} height={14} />
          </div>
        </div>
      ))}
    </div>
  );
}

function ChipSkeletons({ count }: { count: number }) {
  return (
    <div className={styles.portGrid}>
      {Array.from({ length: count }, (_, i) => (
        <Skeleton key={i} width={96} height={26} style={{ borderRadius: 6 }} />
      ))}
    </div>
  );
}

interface AppDetailPanelProps {
  appName: string;
  summary: AppSummary | null;
  destinations: TrafficDestinationDto[];
  clients: TrafficByClientDto[];
  ports: PortRow[];
  destinationsLoading: boolean;
  clientsLoading: boolean;
  /** Shown in place of the data that couldn't be fetched */
  destinationsError: ReactNode;
  clientsError: ReactNode;
  hours: number;
  expanded: boolean;
  onToggleExpand: () => void;
  onClose: () => void;
}

function AppDetailPanel({ appName, summary, destinations, clients, ports, destinationsLoading, clientsLoading, destinationsError, clientsError, hours, expanded, onToggleExpand, onClose }: AppDetailPanelProps) {
  // Only admins can add the token
  const geoIpHint = useAuth().role === 'admin' ? 'Add an IPinfo token in Settings → Traffic.' : 'An admin can add an IPinfo token in Settings.';
  const [tabParam, setTab] = useUrlState<AppDetailTab>('tab', 'overview');
  const peersByDirection = useMemo(() => splitByDirection(destinations), [destinations]);
  // Only published services have visitors, so the tab isn't there for every application
  const tab = tabParam === 'visitors' && !destinationsLoading && peersByDirection.visitors.length === 0 ? 'destinations' : tabParam;

  const total = summary?.totalBytes ?? 0;
  const rxShare = total > 0 ? ((summary?.rxBytes ?? 0) / total) * 100 : 50;

  // A visitor's name says nothing about the service it uses
  const category = useMemo(
    () => peersByDirection.destinations.map(d => (d.domain ? getDomainCategory(d.domain) : null)).find(Boolean) ?? null,
    [peersByDirection],
  );

  const asnRollup = useMemo(() => {
    const map = new Map<string, number>();
    for (const d of destinations) {
      if (!d.asn) continue;
      map.set(d.asn, (map.get(d.asn) ?? 0) + d.totalBytes);
    }
    return [...map.entries()].sort((a, b) => b[1] - a[1]).slice(0, 6);
  }, [destinations]);

  const countryRollup = useMemo(() => {
    const map = new Map<string, number>();
    for (const d of destinations) {
      if (!d.countryCode) continue;
      map.set(d.countryCode, (map.get(d.countryCode) ?? 0) + d.totalBytes);
    }
    return [...map.entries()].sort((a, b) => b[1] - a[1]).slice(0, 8);
  }, [destinations]);

  // Private and link-local addresses have no network or location, whether or not GeoIP is loaded
  const isLocal = (d: TrafficDestinationDto) => !!d.ip && !isPublicIp(d.ip);
  const onlyLocal = destinations.every(isLocal);
  const localHint = 'All remote hosts have local addresses, which have no network or location data.';
  // Small connections the poller added up: only the largest sums keep their country, and none has a network
  const isSummed = (d: TrafficDestinationDto) => !d.domain && !d.ip;
  const onlySummed = destinations.every(isSummed);
  const onlyLocalOrSummed = destinations.every(d => isLocal(d) || isSummed(d));

  const clientsSorted = useMemo(
    () => [...clients].sort((a, b) => (b.rxBytes + b.txBytes) - (a.rxBytes + a.txBytes)),
    [clients],
  );
  const maxClientBytes = clientsSorted.length > 0 ? clientsSorted[0].rxBytes + clientsSorted[0].txBytes : 0;

  return (
    <DetailPanel
      title={
        <span className={styles.detailTitle}>
          <AppIcon name={appName} size={20} />
          <span className={styles.detailTitleText} title={appName}>{appName}</span>
          {category && (
            <span
              className={styles.categoryChip}
              style={{ borderColor: `${category.color}55`, color: category.color }}
            >
              {category.name}
            </span>
          )}
        </span>
      }
      expanded={expanded}
      onToggleExpand={onToggleExpand}
      onClose={onClose}
    >
      <div className={styles.detailHeaderMeta}>
        {[
          formatTimeRange(hours),
          destinationsError ? '— destinations' : destinationsLoading ? '… destinations' : plural(peersByDirection.destinations.length, 'destination'),
          peersByDirection.visitors.length > 0 && plural(peersByDirection.visitors.length, 'visitor'),
          clientsError ? '— clients' : clientsLoading ? '… clients' : plural(clients.length, 'client'),
        ].filter(Boolean).join(' · ')}
      </div>

      <div className={styles.summaryStrip}>
        <div className={styles.summaryCard}>
          <span className={styles.summaryLabel}>Download</span>
          <span className={`${styles.summaryValue} ${styles.download}`}>{formatBytes(summary?.rxBytes ?? 0)}</span>
        </div>
        <div className={styles.summaryCard}>
          <span className={styles.summaryLabel}>Upload</span>
          <span className={`${styles.summaryValue} ${styles.upload}`}>{formatBytes(summary?.txBytes ?? 0)}</span>
        </div>
        <div className={styles.summaryCard}>
          <span className={styles.summaryLabel}>Total</span>
          <span className={styles.summaryValue}>{formatBytes(total)}</span>
        </div>
        <div className={styles.summaryCard}>
          <span className={styles.summaryLabel}>Share</span>
          <span className={styles.summaryValue}>{formatShare(summary?.percentage ?? 0, summary?.totalBytes)}</span>
        </div>
      </div>

      <div className={styles.ratioBar} title={`${rxShare.toFixed(0)}% down / ${(100 - rxShare).toFixed(0)}% up`}>
        <div className={styles.ratioRx} style={{ width: `${rxShare}%` }} />
        <div className={styles.ratioTx} style={{ width: `${100 - rxShare}%` }} />
      </div>

      <div className={styles.detailTabs}>
        <Tabs
          size="small"
          value={tab}
          onChange={setTab}
          items={[
            { id: 'overview', label: 'Overview', icon: mdiPulse },
            { id: 'destinations', label: 'Destinations', icon: mdiEarth, count: peersByDirection.destinations.length },
            ...(tab === 'visitors' || peersByDirection.visitors.length > 0
              ? [{ id: 'visitors' as const, label: 'Visitors', icon: mdiLocationEnter, count: peersByDirection.visitors.length }]
              : []),
            { id: 'clients', label: 'Clients', icon: mdiAccountMultiple, count: clients.length },
          ]}
        />
      </div>

      {tab === 'overview' && (
        <>
          {(destinationsLoading || ports.length > 0) && (
            <div className={styles.sideSection}>
              <div className={styles.sideSectionTitle}><MdiIcon path={mdiLan} size={13} /> Ports & Protocols</div>
              {destinationsLoading ? <ChipSkeletons count={3} /> : (
                <div className={styles.portGrid}>
                  {ports.map(p => (
                    <div key={`${p.port}:${p.protocol ?? ''}`} className={styles.portChip}>
                      <PortProtocolBadge protocol={p.protocol} />
                      <span className={styles.portNum}>:{p.port}</span>
                      <span className={styles.portBytes}>{formatBytes(p.totalBytes)}</span>
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}

          {(destinationsLoading || destinations.length > 0) && (
            <div className={styles.sideSection}>
              <div className={styles.sideSectionTitle}><MdiIcon path={mdiServerNetwork} size={13} /> Networks (ASN)</div>
              {destinationsLoading ? <ChipSkeletons count={4} /> : asnRollup.length === 0 ? (
                <div className={styles.emptyHint}>{onlyLocal ? localHint : onlySummed ? 'Small connections are added up without their network.' : onlyLocalOrSummed ? 'No network data for these connections.' : <>No ASN data — the GeoIP database isn't loaded. {geoIpHint}</>}</div>
              ) : (
                <div className={styles.portGrid}>
                  {asnRollup.map(([asn, bytes]) => (
                    <div key={asn} className={styles.portChip} title={asn}>
                      <span className={styles.asnName}><AsnIcon asName={asn} size={12} />{asn}</span>
                      <span className={styles.portBytes}>{formatBytes(bytes)}</span>
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}

          {(destinationsLoading || destinations.length > 0) && (
            <div className={styles.sideSection}>
              <div className={styles.sideSectionTitle}><MdiIcon path={mdiMapMarker} size={13} /> Countries</div>
              {destinationsLoading ? <ChipSkeletons count={4} /> : countryRollup.length === 0 ? (
                <div className={styles.emptyHint}>{onlyLocal ? localHint : onlyLocalOrSummed ? 'No country data for these connections.' : <>No geo data — the GeoIP database isn't loaded. {geoIpHint}</>}</div>
              ) : (
                <div className={styles.portGrid}>
                  {countryRollup.map(([code, bytes]) => (
                    <div key={code} className={styles.portChip} title={code}>
                      <CountryFlag code={code} />
                      <span className={styles.portNum}>{code}</span>
                      <span className={styles.portBytes}>{formatBytes(bytes)}</span>
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}

          <div className={styles.overviewCols}>
            {(peersByDirection.destinations.length > 0 || peersByDirection.visitors.length === 0) && (
              <div className={styles.sideSection}>
                <div className={styles.sideSectionTitle}><MdiIcon path={mdiEarth} size={13} /> Top Destinations</div>
                {destinationsLoading ? (
                  <div className={styles.detailList}>
                    {Array.from({ length: 5 }, (_, i) => (
                      <div key={i} className={styles.detailItem}>
                        <div className={styles.destInfo}>
                          <Skeleton width="60%" height={12} />
                          <Skeleton width="40%" height={10} style={{ marginTop: 4 }} />
                        </div>
                        <Skeleton width={80} height={12} />
                      </div>
                    ))}
                  </div>
                ) : destinationsError ? destinationsError : destinations.length === 0 ? (
                  <div className={styles.emptyDetail}>No destination data yet.</div>
                ) : (
                  <TopPeers list={peersByDirection.destinations} noun="destinations" onViewAll={() => setTab('destinations')} />
                )}
              </div>
            )}

            {peersByDirection.visitors.length > 0 && (
              <div className={styles.sideSection}>
                <div className={styles.sideSectionTitle}><MdiIcon path={mdiLocationEnter} size={13} /> Top Visitors</div>
                <TopPeers list={peersByDirection.visitors} noun="visitors" onViewAll={() => setTab('visitors')} />
              </div>
            )}

            <div className={styles.sideSection}>
              <div className={styles.sideSectionTitle}><MdiIcon path={mdiAccountMultiple} size={13} /> Top Clients</div>
              {clientsLoading ? (
                <div className={styles.clientBars}>
                  {Array.from({ length: 5 }, (_, i) => (
                    <div key={i} className={styles.clientBar}>
                      <div className={styles.clientBarTop}>
                        <Skeleton width="55%" height={12} />
                        <Skeleton width={54} height={11} />
                      </div>
                      <Skeleton width="100%" height={4} />
                    </div>
                  ))}
                </div>
              ) : clientsError ? clientsError : clientsSorted.length === 0 ? (
                <div className={styles.emptyDetail}>No client data available.</div>
              ) : (
                <div className={styles.clientBars}>
                  {clientsSorted.slice(0, 5).map((c, i) => (
                    <ClientBar key={`${c.sourceIp}-${i}`} client={c} maxBytes={maxClientBytes} />
                  ))}
                </div>
              )}
              {clientsSorted.length > 5 && (
                <button className={styles.moreLink} onClick={() => setTab('clients')}>
                  View all {clientsSorted.length} clients
                </button>
              )}
            </div>
          </div>
        </>
      )}

      {(tab === 'destinations' || tab === 'visitors') && (
        destinationsLoading ? (
          <CardSkeletons count={6} />
        ) : destinationsError ? destinationsError : peersByDirection[tab].length === 0 ? (
          <div className={styles.emptyTab}>
            <MdiIcon path={mdiEarth} size={20} className={styles.emptyTabIcon} />
            <span>No destination data for {formatTimeRange(hours)}</span>
          </div>
        ) : (
          <div className={styles.destCards}>
            {peersByDirection[tab].map((d, i) => (
              <DestinationCard key={i} dest={d} rank={i + 1} maxBytes={peersByDirection[tab][0].totalBytes} />
            ))}
          </div>
        )
      )}

      {tab === 'clients' && (
        clientsLoading ? (
          <CardSkeletons count={4} />
        ) : clientsError ? clientsError : clientsSorted.length === 0 ? (
          <div className={styles.emptyTab}>
            <MdiIcon path={mdiAccountMultiple} size={20} className={styles.emptyTabIcon} />
            <span>No client data for {formatTimeRange(hours)}</span>
          </div>
        ) : (
          <div className={styles.clientCards}>
            {clientsSorted.map((c, i) => (
              <ClientCard key={`${c.sourceIp}-${i}`} client={c} rank={i + 1} maxBytes={maxClientBytes} appTotal={total} />
            ))}
          </div>
        )
      )}
    </DetailPanel>
  );
}

function TopPeers({ list, noun, onViewAll }: { list: TrafficDestinationDto[]; noun: string; onViewAll: () => void }) {
  return (
    <>
      <div className={styles.detailList}>
        {list.slice(0, 5).map((d, i) => <DestinationRow key={i} dest={d} />)}
      </div>
      {list.length > 5 && (
        <button className={styles.moreLink} onClick={onViewAll}>
          View all {list.length} {noun}
        </button>
      )}
    </>
  );
}

function DestinationCard({ dest, rank, maxBytes }: { dest: TrafficDestinationDto; rank: number; maxBytes: number }) {
  const label = destinationLabel(dest);
  const category = dest.domain && !dest.isInbound ? getDomainCategory(dest.domain) : null;
  const pct = maxBytes > 0 ? (dest.totalBytes / maxBytes) * 100 : 0;
  const rxShare = dest.totalBytes > 0 ? (dest.rxBytes / dest.totalBytes) * 100 : 50;

  return (
    <div className={styles.destCard}>
      <div className={styles.destCardHeader}>
        <span className={styles.destCardRank}>#{rank}</span>
        <DestinationIcon domain={dest.domain} asn={dest.asn} size={16} className={styles.favicon} />
        <div className={styles.destCardName}>
          <span className={styles.destCardDomain} title={label}>{label}</span>
          {dest.ip && dest.domain && <span className={styles.destCardIp} title={dest.ip}>{dest.ip}</span>}
        </div>
        <span className={styles.destCardTotal}>{formatBytes(dest.totalBytes)}</span>
      </div>

      <div className={styles.destCardBarTrack}>
        <div className={styles.destCardBarRx} style={{ width: `${pct * (rxShare / 100)}%` }} />
        <div className={styles.destCardBarTx} style={{ width: `${pct * ((100 - rxShare) / 100)}%` }} />
      </div>

      <div className={styles.destCardMetaRow}>
        {dest.countryCode && (
          <span className={styles.destMetaChip}>
            <CountryFlag code={dest.countryCode} size={14} />
            {dest.countryCode}
          </span>
        )}
        {category && (
          <span className={styles.destMetaChip} style={{ borderColor: `${category.color}55`, color: category.color }}>{category.name}</span>
        )}
        <PortProtocolBadge protocol={dest.protocol} port={dest.port} portPrefix="Port " />
        {dest.asn && <span className={styles.destMetaChip} title={dest.asn}><AsnIcon asName={dest.asn} size={12} />{dest.asn}</span>}
      </div>

      <div className={styles.destCardStats}>
        <span className={styles.download}><MdiIcon path={mdiArrowDown} size={10} />{formatBytes(dest.rxBytes)}</span>
        <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={10} />{formatBytes(dest.txBytes)}</span>
      </div>
    </div>
  );
}

function ClientBar({ client, maxBytes }: { client: TrafficByClientDto; maxBytes: number }) {
  const total = client.rxBytes + client.txBytes;
  const pct = maxBytes > 0 ? (total / maxBytes) * 100 : 0;
  const rxShare = total > 0 ? (client.rxBytes / total) * 100 : 50;
  return (
    <div className={styles.clientBar}>
      <div className={styles.clientBarTop}>
        <span className={styles.clientBarIdentity}>
          <ClientIcon ip={client.sourceIp} hostname={client.hostname} size={14} className={styles.clientBarIcon} />
          <span className={styles.clientBarName} title={`${clientLabel(client)} (${client.sourceIp})`}>{clientLabel(client)}</span>
        </span>
        <span className={styles.clientBarTotal}>{formatBytes(total)}</span>
      </div>
      <div className={styles.destCardBarTrack}>
        <div className={styles.destCardBarRx} style={{ width: `${pct * (rxShare / 100)}%` }} />
        <div className={styles.destCardBarTx} style={{ width: `${pct * ((100 - rxShare) / 100)}%` }} />
      </div>
    </div>
  );
}

function ClientCard({ client, rank, maxBytes, appTotal }: { client: TrafficByClientDto; rank: number; maxBytes: number; appTotal: number }) {
  const total = client.rxBytes + client.txBytes;
  const pct = maxBytes > 0 ? (total / maxBytes) * 100 : 0;
  const rxShare = total > 0 ? (client.rxBytes / total) * 100 : 50;
  const share = appTotal > 0 ? (total / appTotal) * 100 : 0;
  return (
    <div className={styles.destCard}>
      <div className={styles.destCardHeader}>
        <span className={styles.destCardRank}>#{rank}</span>
        <ClientIcon ip={client.sourceIp} hostname={client.hostname} size={16} className={styles.clientBarIcon} />
        <div className={styles.destCardName}>
          <span className={styles.destCardDomain} title={clientLabel(client)}>{clientLabel(client)}</span>
          <span className={styles.destCardIp} title={client.sourceIp}>{client.sourceIp}</span>
        </div>
        <span className={styles.destCardTotal}>{formatBytes(total)}</span>
      </div>
      <div className={styles.destCardBarTrack}>
        <div className={styles.destCardBarRx} style={{ width: `${pct * (rxShare / 100)}%` }} />
        <div className={styles.destCardBarTx} style={{ width: `${pct * ((100 - rxShare) / 100)}%` }} />
      </div>
      <div className={styles.destCardMetaRow}>
        <span className={styles.destMetaChip}>{share.toFixed(1)}% of app</span>
        <span className={styles.destMetaChip}>{rxShare.toFixed(0)}% down</span>
      </div>
      <div className={styles.destCardStats}>
        <span className={styles.download}><MdiIcon path={mdiArrowDown} size={10} />{formatBytes(client.rxBytes)}</span>
        <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={10} />{formatBytes(client.txBytes)}</span>
      </div>
    </div>
  );
}

function DestinationRow({ dest }: { dest: TrafficDestinationDto }) {
  const domain = dest.domain;
  const ip = dest.ip;
  return (
    <div className={styles.detailItem}>
      <div className={styles.destInfo}>
        <div className={styles.destDomain} title={destinationLabel(dest)}>
          <DestinationIcon domain={domain} asn={dest.asn} size={16} className={styles.favicon} />
          {destinationLabel(dest)}
        </div>
        {ip && (
          <div className={styles.destIp} title={ip}>
            {dest.isInbound
              // The port is the one of our own service, not the visitor's
              ? <>{ip}{dest.port ? ` · port ${dest.port}` : ''}{dest.protocol ? `/${dest.protocol}` : ''}</>
              : <>{ip}{dest.port ? `:${dest.port}` : ''}{dest.protocol ? `/${dest.protocol}` : ''}</>}
          </div>
        )}
        {(dest.asn || dest.countryCode) && (
          <div className={styles.destAsn} title={dest.asn ?? dest.countryCode ?? ''}>
            {dest.countryCode && <CountryFlag code={dest.countryCode} size={14} />}
            {dest.asn && <AsnIcon asName={dest.asn} size={12} />}
            {dest.asn ?? dest.countryCode}
          </div>
        )}
      </div>
      <div className={styles.detailStats}>
        <span className={styles.download}><MdiIcon path={mdiArrowDown} size={10} />{formatBytes(dest.rxBytes)}</span>
        <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={10} />{formatBytes(dest.txBytes)}</span>
      </div>
    </div>
  );
}




