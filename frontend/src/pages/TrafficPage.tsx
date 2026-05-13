import { useState, useMemo, useEffect, useRef, useCallback } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api, type TrafficDestinationDto, type TrafficPortBreakdownDto } from '../api';
import { Card, EmptyState, SkeletonStatRow, SkeletonChart, SkeletonTable } from '../components/ui';
import { formatBytes } from '../utils';
import { MdiIcon } from '../components/MdiIcon';
import { mdiPulse, mdiArrowDown, mdiArrowUp, mdiChevronRight, mdiEarth, mdiAccountMultiple, mdiMagnify } from '@mdi/js';
import { AppIcon, getAppColor, FaviconImg, useFaviconColors } from '../components/AppIcons';
import { TimeRangeSelector, DEFAULT_HOURS, formatTimeRange, ExternalTrafficToggle, useExternalOnly } from '../components/TimeRangeSelector';
import { TrafficTimeline } from '../components/TrafficTimeline';
import { DetailPanel } from '../components/DetailPanel';
import { useResizableColumns } from '../hooks/useResizableColumns';
import { useIsMobile } from '../hooks/useIsMobile';
import { SortableHeader } from '../components/SortableHeader';
import { ExportButton } from '../components/ExportButton';
import { PageHeader } from '../components/PageHeader';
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
type SortDir = 'asc' | 'desc';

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

export function TrafficPage() {
  const isMobile = useIsMobile();
  const [sortKey, setSortKey] = useState<SortKey>('totalBytes');
  const [sortDir, setSortDir] = useState<SortDir>('desc');
  const [selectedApp, setSelectedApp] = useState<string | null>(null);
  const [detailExpanded, setDetailExpanded] = useState(false);
  const [search, setSearch] = useState('');
  const [debouncedSearch, setDebouncedSearch] = useState('');
  const [hours, setHours] = useState(DEFAULT_HOURS);
  const [externalOnly, setExternalOnly] = useExternalOnly();

  // Debounce search input (400ms)
  useEffect(() => {
    const timer = setTimeout(() => setDebouncedSearch(search.trim()), 400);
    return () => clearTimeout(timer);
  }, [search]);

  const isSearchMode = debouncedSearch.length >= 2;

  const { data, isLoading } = useQuery({
    queryKey: ['traffic', hours, externalOnly],
    queryFn: () => api.getTrafficApplications(hours, undefined, externalOnly),
    refetchInterval: 5_000,
  });

  const { data: searchData, isFetching: isSearching } = useQuery({
    queryKey: ['traffic-search', debouncedSearch, hours, externalOnly],
    queryFn: () => api.searchTraffic(debouncedSearch, hours, externalOnly),
    enabled: isSearchMode,
  });

  const { data: appClients } = useQuery({
    queryKey: ['traffic-app-clients', selectedApp, hours, externalOnly],
    queryFn: () => api.getTrafficAppClients(selectedApp!, hours, externalOnly),
    enabled: !!selectedApp && !isSearchMode,
  });

  const { data: appDestinations } = useQuery({
    queryKey: ['traffic-app-destinations', selectedApp, hours, externalOnly],
    queryFn: () => api.getTrafficAppDestinations(selectedApp!, hours, externalOnly),
    enabled: !!selectedApp && !isSearchMode,
  });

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
        let cmp = 0;
        if (typeof av === 'number' && typeof bv === 'number') cmp = av - bv;
        else cmp = String(av).localeCompare(String(bv));
        return sortDir === 'asc' ? cmp : -cmp;
      });
    }
    if (!data) return [];
    return [...data.applications].sort((a, b) => {
      const av = getSortValue(a, sortKey);
      const bv = getSortValue(b, sortKey);
      let cmp = 0;
      if (typeof av === 'number' && typeof bv === 'number') cmp = av - bv;
      else cmp = String(av).localeCompare(String(bv));
      return sortDir === 'asc' ? cmp : -cmp;
    });
  }, [data, searchData, isSearchMode, sortKey, sortDir]);

  // Port breakdown for the selected app (from main data, not search)
  const selectedPortBreakdown = useMemo<TrafficPortBreakdownDto[]>(() => {
    if (!selectedApp || !data) return [];
    const app = data.applications.find(a => a.application === selectedApp);
    return app?.portBreakdown ?? [];
  }, [selectedApp, data]);

  function toggleSort(key: SortKey) {
    if (sortKey === key) setSortDir(d => d === 'asc' ? 'desc' : 'asc');
    else { setSortKey(key); setSortDir(key === 'application' ? 'asc' : 'desc'); }
  }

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
      <PageHeader title="Traffic by Application">
        <ExportButton csvUrl={api.exportTrafficCsv(hours)} jsonUrl={api.exportTrafficJson(hours)} />
        <TimeRangeSelector value={hours} onChange={setHours} />
        <ExternalTrafficToggle value={externalOnly} onChange={setExternalOnly} />
      </PageHeader>

      {isLoading ? (
        <>
          <SkeletonStatRow count={2} />
          <Card title="Top Applications"><SkeletonChart height={300} /></Card>
          <SkeletonTable cols={5} rows={8} />
        </>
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

          <Card title={`Bandwidth Timeline (${formatTimeRange(hours)})`}>
            <TrafficTimeline hours={hours} externalOnly={externalOnly} />
          </Card>

          <Card title={`Top Applications (${formatTimeRange(hours)})`}>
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
                  onClick={() => setSelectedApp(prev => prev === b.name ? null : b.name)}
                  onMouseEnter={() => setHoveredBubble(b.name)}
                  onMouseLeave={() => setHoveredBubble(null)}
                >
                  <AppIcon name={b.name} size={Math.max(16, Math.round(b.r * 0.52))} />
                  {b.r >= 26 && <span className={styles.bubbleName}>{b.name}</span>}
                  {b.r >= 40 && <span className={styles.bubblePercent}>{b.percentage}%</span>}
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
                    <div className={styles.bubbleTooltipTotal}>{formatBytes(b.total)} total ({b.percentage}%)</div>
                  </div>
                );
              })()}
            </div>
          </Card>

          <div className={`${styles.splitLayout} ${detailExpanded ? styles.splitExpanded : ''}`}>
            <div className={styles.splitMain}>
              <Card title="Application Breakdown">
                <div className={styles.searchWrap}>
                  <MdiIcon path={mdiMagnify} size={14} className={styles.searchIcon} />
                  <input
                    type="text"
                    className={styles.searchInput}
                    placeholder="Search by app, domain, IP, ASN, or client…"
                    value={search}
                    onChange={(e) => setSearch(e.target.value)}
                  />
                  {search && (
                    <button className={styles.searchClear} onClick={() => setSearch('')}>✕</button>
                  )}
                  {isSearching && <span className={styles.searchSpinner} />}
                </div>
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
                          onClick={() => setSelectedApp(selectedApp === a.application ? null : a.application)}
                        >
                          <td className={styles.appName} title={a.application}>
                            <MdiIcon path={mdiChevronRight} size={12} className={`${styles.rowChevron} ${selectedApp === a.application ? styles.rowChevronActive : ''}`} />
                            <AppIcon name={a.application} />
                            <span>{a.application}</span>
                          </td>
                          <td className={styles.thRight}>
                            <span className={styles.download}><MdiIcon path={mdiArrowDown} size={11} />{formatBytes(a.rxBytes)}</span>
                          </td>
                          <td className={styles.thRight}>
                            <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={11} />{formatBytes(a.txBytes)}</span>
                          </td>
                          <td className={styles.thRight}>{formatBytes(a.totalBytes)}</td>
                          <td className={styles.thRight}>{a.percentage}%</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              </Card>
            </div>

            {selectedApp && (
              <div className={styles.splitSide}>
                <DetailPanel
                  title={selectedApp}
                  expanded={detailExpanded}
                  onToggleExpand={() => setDetailExpanded(e => !e)}
                  onClose={() => { setSelectedApp(null); setDetailExpanded(false); }}
                >

                  {selectedPortBreakdown.length > 0 && (
                    <div className={styles.sideSection}>
                      <div className={styles.sideSectionTitle}>Ports</div>
                      <div className={styles.portGrid}>
                        {selectedPortBreakdown.map(p => (
                          <div key={p.port} className={styles.portChip}>
                            <span className={styles.portNum}>:{p.port}</span>
                            <span className={styles.portBytes}>{formatBytes(p.totalBytes)}</span>
                          </div>
                        ))}
                      </div>
                    </div>
                  )}

                  <div className={styles.sideSection}>
                    <div className={styles.sideSectionTitle}><MdiIcon path={mdiEarth} size={13} /> Destinations</div>
                    {isSearchMode ? (
                      !searchSelectedApp?.destinations.length ? (
                        <div className={styles.emptyDetail}>No destination data.</div>
                      ) : (
                        <div className={styles.detailList}>
                          {searchSelectedApp.destinations.map((d, i) => (
                            <DestinationRow key={i} dest={d} />
                          ))}
                        </div>
                      )
                    ) : (
                      !appDestinations || appDestinations.length === 0 ? (
                        <div className={styles.emptyDetail}>No destination data yet.</div>
                      ) : (
                        <div className={styles.detailList}>
                          {appDestinations.map((d, i) => (
                            <DestinationRow key={i} dest={d} />
                          ))}
                        </div>
                      )
                    )}
                  </div>

                  <div className={styles.sideSection}>
                    <div className={styles.sideSectionTitle}><MdiIcon path={mdiAccountMultiple} size={13} /> Clients</div>
                    {isSearchMode ? (
                      !searchSelectedApp?.clients.length ? (
                        <div className={styles.emptyDetail}>No client data.</div>
                      ) : (
                        <div className={styles.detailList}>
                          {searchSelectedApp.clients.map((c) => (
                            <div key={c.sourceIp} className={styles.detailItem}>
                              <div className={styles.detailName} title={c.hostname || c.sourceIp}>{c.hostname || c.sourceIp}</div>
                              <div className={styles.detailStats}>
                                <span className={styles.download}><MdiIcon path={mdiArrowDown} size={10} />{formatBytes(c.rxBytes)}</span>
                                <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={10} />{formatBytes(c.txBytes)}</span>
                              </div>
                            </div>
                          ))}
                        </div>
                      )
                    ) : (
                      !appClients || appClients.length === 0 ? (
                        <div className={styles.emptyDetail}>No client data available.</div>
                      ) : (
                        <div className={styles.detailList}>
                          {appClients.map((c) => (
                            <div key={c.sourceIp} className={styles.detailItem}>
                              <div className={styles.detailName} title={c.hostname || c.sourceIp}>{c.hostname || c.sourceIp}</div>
                              <div className={styles.detailStats}>
                                <span className={styles.download}><MdiIcon path={mdiArrowDown} size={10} />{formatBytes(c.rxBytes)}</span>
                                <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={10} />{formatBytes(c.txBytes)}</span>
                              </div>
                            </div>
                          ))}
                        </div>
                      )
                    )}
                  </div>
                </DetailPanel>
              </div>
            )}
          </div>
        </>
      )}
    </div>
  );
}

function DestinationRow({ dest }: { dest: TrafficDestinationDto }) {
  const domain = dest.domain;
  const ip = dest.ip;
  // Extract root domain for favicon (strip subdomains for cleaner lookup)
  const faviconDomain = domain ? extractRootDomain(domain) : null;
  // ASN-derived fallback domain (e.g. "Fastly, Inc." → "fastly.com")
  const asnDomain = dest.asn ? asnToFaviconDomain(dest.asn) : null;
  return (
    <div className={styles.detailItem}>
      <div className={styles.destInfo}>
        <div className={styles.destDomain} title={domain || ip || 'Unknown'}>
          {(faviconDomain || asnDomain) && (
            <FaviconImg
              domain={(faviconDomain || asnDomain)!}
              fallbackDomain={faviconDomain && asnDomain && faviconDomain !== asnDomain ? asnDomain : undefined}
              size={16}
              className={styles.favicon}
            />
          )}
          {domain || ip || 'Unknown'}
        </div>
        {ip && <div className={styles.destIp} title={ip}>{ip}{dest.port ? `:${dest.port}` : ''}{dest.protocol ? `/${dest.protocol}` : ''}</div>}
        {dest.asn && <div className={styles.destAsn} title={dest.asn}>{dest.asn}</div>}
      </div>
      <div className={styles.detailStats}>
        <span className={styles.download}><MdiIcon path={mdiArrowDown} size={10} />{formatBytes(dest.rxBytes)}</span>
        <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={10} />{formatBytes(dest.txBytes)}</span>
      </div>
    </div>
  );
}

/** Extract root domain for favicon lookup, handling edge cases like one.one.one.one */
function extractRootDomain(domain: string): string {
  // Special multi-label TLDs / known domains that shouldn't be stripped
  const parts = domain.toLowerCase().split('.');
  // If all parts are the same word (e.g. one.one.one.one), return as-is
  if (parts.length > 2 && new Set(parts).size === 1) return domain;
  // Standard: keep last two segments
  if (parts.length <= 2) return domain;
  return domain.replace(/^.*?\.(?=[^.]+\.[^.]+$)/, '');
}

/** Best-effort: extract a plausible .com domain from an ASN org name */
function asnToFaviconDomain(asn: string): string | null {
  // Common ASN name patterns: "Google LLC", "Fastly, Inc.", "Amazon.com, Inc.", "Cloudflare, Inc."
  const cleaned = asn
    .replace(/,?\s*(Inc\.?|Incorporated|LLC|Ltd\.?|Limited|GmbH|B\.V\.?|Corp\.?|Corporation|Company|Co\.?|S\.A\.?|AG|plc)\s*/gi, '')
    .replace(/[^a-zA-Z0-9. ]/g, '')
    .trim();
  if (!cleaned) return null;
  // If the name already contains a dot (e.g. "Amazon.com"), use it
  if (cleaned.includes('.')) {
    const dotPart = cleaned.split(/\s+/).find(p => p.includes('.'));
    if (dotPart) return dotPart.toLowerCase();
  }
  // Otherwise take the first word and append .com
  const firstWord = cleaned.split(/\s+/)[0];
  return firstWord ? `${firstWord.toLowerCase()}.com` : null;
}
