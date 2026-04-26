import { useState, useMemo, useEffect } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api, type TrafficDestinationDto } from '../api';
import { Card, EmptyState, SkeletonStatRow, SkeletonChart, SkeletonTable } from '../components/ui';
import { formatBytes } from '../utils';
import { Activity, ArrowDown, ArrowUp, ChevronUp, ChevronDown, Globe, Users, Search } from 'lucide-react';
import { AppIcon, getAppColor, FaviconImg } from '../components/AppIcons';
import { TimeRangeSelector, DEFAULT_HOURS, formatTimeRange } from '../components/TimeRangeSelector';
import { BarChart, Bar, XAxis, YAxis, Tooltip, ResponsiveContainer, Cell } from 'recharts';
import { useResizableColumns } from '../hooks/useResizableColumns';
import styles from './TrafficPage.module.css';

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
  const [sortKey, setSortKey] = useState<SortKey>('totalBytes');
  const [sortDir, setSortDir] = useState<SortDir>('desc');
  const [selectedApp, setSelectedApp] = useState<string | null>(null);
  const [search, setSearch] = useState('');
  const [debouncedSearch, setDebouncedSearch] = useState('');
  const [hours, setHours] = useState(DEFAULT_HOURS);

  // Debounce search input (400ms)
  useEffect(() => {
    const timer = setTimeout(() => setDebouncedSearch(search.trim()), 400);
    return () => clearTimeout(timer);
  }, [search]);

  const isSearchMode = debouncedSearch.length >= 2;

  const { data, isLoading } = useQuery({
    queryKey: ['traffic', hours],
    queryFn: () => api.getTrafficApplications(hours),
    refetchInterval: 5_000,
  });

  const { data: searchData, isFetching: isSearching } = useQuery({
    queryKey: ['traffic-search', debouncedSearch, hours],
    queryFn: () => api.searchTraffic(debouncedSearch, hours),
    enabled: isSearchMode,
  });

  const { data: appClients } = useQuery({
    queryKey: ['traffic-app-clients', selectedApp, hours],
    queryFn: () => api.getTrafficAppClients(selectedApp!, hours),
    enabled: !!selectedApp && !isSearchMode,
  });

  const { data: appDestinations } = useQuery({
    queryKey: ['traffic-app-destinations', selectedApp, hours],
    queryFn: () => api.getTrafficAppDestinations(selectedApp!, hours),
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

  function toggleSort(key: SortKey) {
    if (sortKey === key) setSortDir(d => d === 'asc' ? 'desc' : 'asc');
    else { setSortKey(key); setSortDir(key === 'application' ? 'asc' : 'desc'); }
  }

  const { widths: colWidths, startResize, activeCol } = useResizableColumns('traffic-cols', [280, 130, 130, 130, 70]);

  function SortHeader({ label, sortId, align, colIndex }: { label: string; sortId: SortKey; align?: 'right'; colIndex: number }) {
    const active = sortKey === sortId;
    return (
      <th
        className={`${styles.sortable} ${align === 'right' ? styles.thRight : ''}`}
        onClick={() => toggleSort(sortId)}
      >
        <span className={styles.thContent}>
          {label}
          {active && (sortDir === 'asc' ? <ChevronUp size={12} /> : <ChevronDown size={12} />)}
        </span>
        <span
          className={`col-resizer${activeCol === colIndex ? ' col-resizer-active' : ''}`}
          onMouseDown={e => startResize(colIndex, e)}
        />
      </th>
    );
  }

  const chartData = data?.applications.slice(0, 10).map((a) => ({
    name: a.application,
    total: a.totalBytes,
    tx: a.txBytes,
    rx: a.rxBytes,
  })) ?? [];

  return (
    <div className={styles.page}>
      <div className={styles.pageHeader}>
        <h1 className={styles.title}>Traffic by Application</h1>
        <TimeRangeSelector value={hours} onChange={setHours} />
      </div>

      {isLoading ? (
        <>
          <SkeletonStatRow count={2} />
          <Card title="Top Applications"><SkeletonChart height={300} /></Card>
          <SkeletonTable cols={5} rows={8} />
        </>
      ) : !data || data.applications.length === 0 ? (
        <Card>
          <EmptyState icon={<Activity size={24} />} title="No traffic data" description="Traffic analysis will appear once devices are reporting." />
        </Card>
      ) : (
        <>
          <div className={styles.statsRow}>
            <Card title="Download">
              <div className={`${styles.bigStat} ${styles.download}`}><ArrowDown size={18} />{formatBytes(data.totalRxBytes)}</div>
            </Card>
            <Card title="Upload">
              <div className={`${styles.bigStat} ${styles.upload}`}><ArrowUp size={18} />{formatBytes(data.totalTxBytes)}</div>
            </Card>
          </div>

          <Card title={`Top Applications (${formatTimeRange(hours)})`}>
            <div className={styles.chart}>
              <ResponsiveContainer width="100%" height={300}>
                <BarChart data={chartData} layout="vertical" margin={{ left: 80 }}>
                  <XAxis type="number" tickFormatter={(v: number) => formatBytes(v)} stroke="#6b7280" fontSize={11} />
                  <YAxis type="category" dataKey="name" stroke="#6b7280" fontSize={12} width={80} />
                  <Tooltip
                    contentStyle={{ background: '#1c1e21', border: '1px solid #2e3035', borderRadius: 6, fontSize: 12, color: '#e5e7eb' }}
                    labelStyle={{ color: '#9ca3af' }}
                    itemStyle={{ color: '#e5e7eb' }}
                    formatter={(value) => formatBytes(Number(value))}
                    cursor={{ fill: 'rgba(255,255,255,0.04)' }}
                  />
                  <Bar dataKey="total" radius={[0, 4, 4, 0]}>
                    {chartData.map((entry) => (
                      <Cell key={entry.name} fill={getAppColor(entry.name)} />
                    ))}
                  </Bar>
                </BarChart>
              </ResponsiveContainer>
            </div>
          </Card>

          <div className={styles.splitLayout}>
            <div className={styles.splitMain}>
              <Card title="Application Breakdown">
                <div className={styles.searchWrap}>
                  <Search size={14} className={styles.searchIcon} />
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
                        <SortHeader label="Application" sortId="application" colIndex={0} />
                        <SortHeader label="Download" sortId="rxBytes" align="right" colIndex={1} />
                        <SortHeader label="Upload" sortId="txBytes" align="right" colIndex={2} />
                        <SortHeader label="Total" sortId="totalBytes" align="right" colIndex={3} />
                        <SortHeader label="%" sortId="percentage" align="right" colIndex={4} />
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
                            <AppIcon name={a.application} />
                            <span>{a.application}</span>
                          </td>
                          <td className={styles.thRight}>
                            <span className={styles.download}><ArrowDown size={11} />{formatBytes(a.rxBytes)}</span>
                          </td>
                          <td className={styles.thRight}>
                            <span className={styles.upload}><ArrowUp size={11} />{formatBytes(a.txBytes)}</span>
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
                <Card title={selectedApp}>
                  <button className={styles.closeBtn} onClick={() => setSelectedApp(null)}>✕</button>

                  <div className={styles.sideSection}>
                    <div className={styles.sideSectionTitle}><Globe size={13} /> Destinations</div>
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
                    <div className={styles.sideSectionTitle}><Users size={13} /> Clients</div>
                    {isSearchMode ? (
                      !searchSelectedApp?.clients.length ? (
                        <div className={styles.emptyDetail}>No client data.</div>
                      ) : (
                        <div className={styles.detailList}>
                          {searchSelectedApp.clients.map((c) => (
                            <div key={c.sourceIp} className={styles.detailItem}>
                              <div className={styles.detailName} title={c.hostname || c.sourceIp}>{c.hostname || c.sourceIp}</div>
                              <div className={styles.detailStats}>
                                <span className={styles.download}><ArrowDown size={10} />{formatBytes(c.rxBytes)}</span>
                                <span className={styles.upload}><ArrowUp size={10} />{formatBytes(c.txBytes)}</span>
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
                                <span className={styles.download}><ArrowDown size={10} />{formatBytes(c.rxBytes)}</span>
                                <span className={styles.upload}><ArrowUp size={10} />{formatBytes(c.txBytes)}</span>
                              </div>
                            </div>
                          ))}
                        </div>
                      )
                    )}
                  </div>
                </Card>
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
        {ip && <div className={styles.destIp} title={ip}>{ip}{domain ? '' : ' (no DNS)'}</div>}
        {dest.asn && <div className={styles.destAsn} title={dest.asn}>{dest.asn}</div>}
      </div>
      <div className={styles.detailStats}>
        <span className={styles.download}><ArrowDown size={10} />{formatBytes(dest.rxBytes)}</span>
        <span className={styles.upload}><ArrowUp size={10} />{formatBytes(dest.txBytes)}</span>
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
