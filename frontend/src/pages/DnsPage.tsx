import { useState, useEffect, useRef, useMemo, useCallback } from 'react';
import { useQuery, keepPreviousData } from '@tanstack/react-query';
import {
  api,
  type DnsDomainClientDto,
  type DnsClientDomainDto,
  type DomainIntelResultDto,
} from '../api';
import { Card, StatCard, SkeletonStatRow } from '../components/ui';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { useUrlState, useSetUrlState } from '../hooks/useUrlState';
import { TimeRangeSelector, useTimeRange } from '../components/TimeRangeSelector';
import { MdiIcon } from '../components/MdiIcon';
import { FaviconImg, AsnIcon } from '../components/AppIcons';
import { DeviceIcon, effectiveIcon } from '../components/DeviceIcon';
import { buildFaviconDomains } from '../utils';
import { getDomainCategory, getActiveCategories, CATEGORIES } from '../domainCategories';
import { mdiMagnify, mdiAccount, mdiEarth, mdiChevronRight, mdiChevronLeft, mdiTag } from '@mdi/js';
import styles from './DnsPage.module.css';

const PAGE_SIZE = 50;
const DOMAINS_PAGE_SIZE = 30;

function QueryTypeBadge({ type }: { type: string }) {
  const cls = type === 'A' ? styles.badgeA
    : type === 'AAAA' ? styles.badgeAAAA
      : type === 'MX' ? styles.badgeMX
        : type === 'TXT' ? styles.badgeTXT
          : '';
  return <span className={`${styles.badge} ${cls}`}>{type}</span>;
}

function formatRelative(ts: string): string {
  const diff = (Date.now() - new Date(ts).getTime()) / 1000;
  if (diff < 60) return `${Math.round(diff)}s ago`;
  if (diff < 3600) return `${Math.round(diff / 60)}m ago`;
  if (diff < 86400) return `${Math.round(diff / 3600)}h ago`;
  return `${Math.round(diff / 86400)}d ago`;
}

/** Domain row in the top-domains list with favicon + country + ASN enrichment. */
function DomainInfoBadge({ domain }: { domain: string }) {
  const { data } = useQuery({
    queryKey: ['dns-domain-info', domain],
    queryFn: () => api.getDnsDomainInfo(domain),
    staleTime: 60 * 60 * 1000, // 1 h
    retry: false,
  });
  if (!data) return null;
  return (
    <span className={styles.domainInfoBadge}>
      <span className={styles.domainInfoDot}>·</span>
      {data.countryCode && (
        <img
          className={styles.countryFlag}
          src={`https://flagcdn.com/w20/${data.countryCode.toLowerCase()}.png`}
          alt={data.countryCode}
          title={data.countryName}
          width={16}
          height={11}
        />
      )}
      {data.asName && (
        <span className={styles.asnName}>
          <AsnIcon asName={data.asName} asDomain={data.asDomain} size={12} />
          {data.asName}
        </span>
      )}
    </span>
  );
}

export function DnsPage() {
  const [hours, setHours] = useTimeRange();
  const [selectedDomain] = useUrlState('domain');
  const [selectedClient] = useUrlState('client');
  const setUrlState = useSetUrlState();
  // Domain and client drill-downs are mutually exclusive.
  const selectDomain = (domain: string | null) => setUrlState({ domain, client: null });
  const selectClient = (client: string | null) => setUrlState({ client, domain: null });
  // A merged device is selected by all of its addresses (comma-separated); its first address names it
  const selectedClientIp = selectedClient?.split(',')[0] ?? null;
  const selectedAddressCount = selectedClient ? selectedClient.split(',').length : 0;
  const [queryPage, setQueryPage] = useState(1);
  const [domainPage, setDomainPage] = useState(1);
  const queryLogRef = useRef<HTMLDivElement>(null);
  const [queryFilter, setQueryFilter] = useState('');
  const [debouncedFilter, setDebouncedFilter] = useState('');
  const [categoryFilter, setCategoryFilter] = useUrlState('category');

  // Debounce search input
  useEffect(() => {
    const t = setTimeout(() => setDebouncedFilter(queryFilter), 300);
    return () => clearTimeout(t);
  }, [queryFilter]);

  // Reset pages on filter/hours change
  useEffect(() => { setQueryPage(1); }, [debouncedFilter, hours]);
  useEffect(() => { setDomainPage(1); }, [hours]);

  // Scroll query log into view on page navigation (prevents scroll-to-top on page change)
  useEffect(() => {
    if (queryPage > 1) queryLogRef.current?.scrollIntoView({ behavior: 'smooth', block: 'start' });
  }, [queryPage]);

  const { data: stats, isLoading: statsLoading } = useQuery({
    queryKey: ['dns-stats', hours],
    queryFn: () => api.getDnsStats(hours),
    refetchInterval: 15_000,
  });

  const { data: topDomains, isLoading: domainsLoading } = useQuery({
    queryKey: ['dns-top-domains', hours, domainPage],
    queryFn: () => api.getDnsTopDomains(hours, domainPage, DOMAINS_PAGE_SIZE),
    refetchInterval: 30_000,
  });

  const { data: topClients } = useQuery({
    queryKey: ['dns-top-clients', hours],
    queryFn: () => api.getDnsTopClients(hours),
    refetchInterval: 30_000,
  });

  const { data: clientNames = {} } = useQuery({
    queryKey: ['dns-client-names'],
    queryFn: () => api.getDnsClientNames(),
    staleTime: 60_000,
  });
  const selectedClientLabel = selectedClientIp ? (clientNames[selectedClientIp] ?? selectedClientIp) : null;

  const { data: clients } = useQuery({
    queryKey: ['clients'],
    queryFn: () => api.getClients(),
    staleTime: 60_000,
  });

  const clientIconMap = useMemo(() => {
    const map: Record<string, string> = {};
    if (!clients) return map;
    for (const c of clients) {
      const icon = effectiveIcon(c);
      if (c.ipAddress) map[c.ipAddress] = icon;
    }
    return map;
  }, [clients]);

  const { data: queries, isLoading: queriesLoading } = useQuery({
    queryKey: ['dns-queries', hours, queryPage, debouncedFilter, selectedClient],
    queryFn: () => api.getDnsQueries({
      hours,
      page: queryPage,
      pageSize: PAGE_SIZE,
      domain: debouncedFilter || undefined,
      client: selectedClient ?? undefined,
    }),
    refetchInterval: 15_000,
  });

  const { data: domainClients } = useQuery({
    queryKey: ['dns-domain-clients', selectedDomain, hours],
    queryFn: () => selectedDomain ? api.getDnsDomainClients(selectedDomain, hours) : null,
    enabled: !!selectedDomain,
  });

  const { data: clientDomains } = useQuery({
    queryKey: ['dns-client-domains', selectedClient, hours],
    queryFn: () => selectedClient ? api.getDnsClientDomains(selectedClient, hours) : null,
    enabled: !!selectedClient,
  });

  // Fetch a broader domain set for category filter pills (not limited to current page)
  const { data: allDomainsForCategories } = useQuery({
    queryKey: ['dns-all-domains-categories', hours],
    queryFn: () => api.getDnsTopDomains(hours, 1, 500),
    staleTime: 60_000,
    placeholderData: keepPreviousData,
  });

  // Fetch Cloudflare categories for visible domains (enriches local fallback)
  const domainList = useMemo(() => (topDomains?.items ?? []).map(d => d.domain), [topDomains?.items]);
  const { data: cfCategories } = useQuery({
    queryKey: ['cf-domain-categories', domainList],
    queryFn: () => domainList.length > 0 ? api.getDomainCategories(domainList) : Promise.resolve({} as Record<string, DomainIntelResultDto>),
    enabled: domainList.length > 0,
    staleTime: 60_000,
    placeholderData: keepPreviousData,
  });

  // Resolve category: prefer Cloudflare API result, fall back to local
  const resolveCategory = useCallback((domain: string): { name: string; color: string } | null => {
    const cfResult = cfCategories?.[domain.toLowerCase()];
    if (cfResult && cfResult.categories.length > 0) {
      const cat = cfResult.categories[0];
      // Map Cloudflare category to a local color if available, otherwise use a default
      const localMatch = Object.values(CATEGORIES).find(c => c.name === cat.name);
      return { name: cat.name, color: localMatch?.color ?? '#006fff' };
    }
    // Fall back to local static map
    const local = getDomainCategory(domain);
    return local ? { name: local.name, color: local.color } : null;
  }, [cfCategories]);

  // Compute categories present across ALL top domains (not just current page) for filter pills
  const activeCategories = useMemo(() => {
    const items = allDomainsForCategories?.items ?? topDomains?.items ?? [];
    // Get local categories from the broad list
    const localCats = getActiveCategories(items.map(d => d.domain));
    // Also include Cloudflare categories not in local map
    if (cfCategories) {
      const seen = new Set(localCats);
      for (const result of Object.values(cfCategories)) {
        for (const cat of (result as DomainIntelResultDto).categories) {
          const key = Object.entries(CATEGORIES).find(([, v]) => v.name === cat.name)?.[0];
          if (key && !seen.has(key)) {
            seen.add(key);
            localCats.push(key);
          }
        }
      }
    }
    return localCats;
  }, [allDomainsForCategories?.items, topDomains?.items, cfCategories]);

  // Filter domains by selected category (client-side)
  const filteredDomains = useMemo(() => {
    if (!categoryFilter || !topDomains?.items) return topDomains?.items ?? [];
    const filterCat = CATEGORIES[categoryFilter];
    if (!filterCat) return topDomains?.items ?? [];
    return topDomains.items.filter(d => {
      const resolved = resolveCategory(d.domain);
      return resolved && resolved.name === filterCat.name;
    });
  }, [topDomains?.items, categoryFilter, resolveCategory]);

  const maxDomainCount = filteredDomains[0]?.queryCount ?? 1;
  const maxClientCount = topClients?.items[0]?.queryCount ?? 1;
  const totalQueryPages = queries ? Math.ceil(queries.totalCount / PAGE_SIZE) : 1;
  const totalDomainPages = topDomains ? Math.ceil(topDomains.totalCount / DOMAINS_PAGE_SIZE) : 1;

  const noData = !statsLoading && (stats?.totalQueries ?? 0) === 0;

  return (
    <div className={styles.page}>
      <PageHeader title="DNS Analytics">
        <RefreshButton queryKeys={['dns-stats', 'dns-top-domains', 'dns-top-clients', 'dns-queries', 'dns-domain-clients', 'dns-client-domains']} />
        <TimeRangeSelector value={hours} onChange={setHours} />
      </PageHeader>

      {/* ── Stats ── */}
      <div className={styles.stats}>
        {statsLoading ? (
          <SkeletonStatRow count={4} />
        ) : (
          <>
            <StatCard label="Total Queries" value={(stats?.totalQueries ?? 0).toLocaleString()} />
            <StatCard label="Unique Clients" value={stats?.uniqueClients ?? 0} />
            <StatCard label="Unique Domains" value={(stats?.uniqueDomains ?? 0).toLocaleString()} />
            <StatCard label="Queries / min" value={(stats?.queriesPerMinute ?? 0).toFixed(1)} />
          </>
        )}
      </div>

      {noData ? (
        <Card title="RouterOS Configuration">
          <div className={styles.configBox}>
            <div className={styles.configTitle}>No DNS data yet — configure RouterOS to send logs here:</div>
            <p>Add a remote logging action and enable DNS topic logging:</p>
            <p><code>/system logging action add name=remote-dns remote=YOUR_SERVER_IP remote-port=5353 type=remote</code></p>
            <p><code>/system logging add topics=dns action=remote-dns</code></p>
            <p>Replace <code>YOUR_SERVER_IP</code> with the IP of this server. UDP port 5353 must be reachable from the router.</p>
          </div>
        </Card>
      ) : (
        <>
          {/* ── Category Filters ── */}
          {activeCategories.length > 0 && (
            <div className={styles.categoryFilters}>
              <MdiIcon path={mdiTag} size={13} className={styles.categoryIcon} />
              <button
                className={`${styles.categoryPill} ${!categoryFilter ? styles.categoryPillActive : ''}`}
                onClick={() => setCategoryFilter(null)}
              >
                All
              </button>
              {activeCategories.map(key => {
                const cat = CATEGORIES[key];
                if (!cat) return null;
                return (
                  <button
                    key={key}
                    className={`${styles.categoryPill} ${categoryFilter === key ? styles.categoryPillActive : ''}`}
                    onClick={() => setCategoryFilter(categoryFilter === key ? null : key)}
                    style={categoryFilter === key ? { borderColor: cat.color, color: cat.color } : undefined}
                  >
                    <span className={styles.categoryDot} style={{ background: cat.color }} />
                    {cat.name}
                  </button>
                );
              })}
            </div>
          )}

          {/* ── Top Domains & Top Clients ── */}
          <div className={styles.columns}>
            {/* Domains */}
            <Card
              title="Top Domains"
              actions={
                <div style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
                  <button className={styles.pageBtn} disabled={domainPage <= 1} onClick={() => setDomainPage(p => p - 1)}>‹</button>
                  <span className={styles.pageInfo}>{domainPage}/{totalDomainPages}</span>
                  <button className={styles.pageBtn} disabled={domainPage >= totalDomainPages} onClick={() => setDomainPage(p => p + 1)}>›</button>
                </div>
              }
            >
              {domainsLoading ? (
                <div className={styles.loading}>Loading…</div>
              ) : !filteredDomains.length ? (
                <div className={styles.noData}>{categoryFilter ? 'No domains in this category' : 'No domains'}</div>
              ) : (
                <>
                  <div className={styles.rankList}>
                    {filteredDomains.map((d, i) => {
                      const faviconDomains = buildFaviconDomains(d.domain, null);
                      const domainCat = resolveCategory(d.domain);
                      return (
                        <div
                          key={d.domain}
                          className={`${styles.rankItem} ${selectedDomain === d.domain ? styles.selected : ''}`}
                          onClick={() => selectDomain(selectedDomain === d.domain ? null : d.domain)}
                        >
                          <span className={styles.rankNum}>{(domainPage - 1) * DOMAINS_PAGE_SIZE + i + 1}</span>
                          {faviconDomains.length > 0 && (
                            <FaviconImg
                              domain={faviconDomains[0]}
                              fallbackDomains={faviconDomains.slice(1)}
                              size={14}
                              className={styles.favicon}
                            />
                          )}
                          <div className={styles.rankInfo}>
                            <div className={styles.rankName}>
                              {d.domain}
                              {domainCat && (
                                <span className={styles.categoryBadge} style={{ background: domainCat.color + '22', color: domainCat.color, borderColor: domainCat.color + '44' }}>
                                  {domainCat.name}
                                </span>
                              )}
                            </div>
                            <div className={styles.rankMeta}>
                              {d.clientCount} client{d.clientCount !== 1 ? 's' : ''} · {formatRelative(d.lastSeen)} <DomainInfoBadge domain={d.domain} />
                            </div>
                          </div>
                          <div className={styles.rankBar}>
                            <div className={styles.rankBarFill} style={{ width: `${Math.round((d.queryCount / maxDomainCount) * 100)}%` }} />
                          </div>
                          <span className={styles.rankCount}>{d.queryCount.toLocaleString()}</span>
                        </div>
                      );
                    })}
                  </div>

                  {/* Domain drill-down */}
                  {selectedDomain && domainClients && (
                    <div style={{ marginTop: 16, borderTop: '1px solid var(--border-default)', paddingTop: 12 }}>
                      <div className={styles.detailHeader}>
                        <MdiIcon path={mdiEarth} size={14} />
                        Clients querying <span className={styles.detailTitle}>{selectedDomain}</span>
                      </div>
                      {domainClients.length === 0 ? (
                        <div className={styles.noData}>No client data</div>
                      ) : (
                        <div className={styles.rankList}>
                          {(domainClients as DnsDomainClientDto[]).map(c => (
                            <div key={c.clientIp} className={styles.rankItem}
                              onClick={() => selectClient(c.clientIp)}
                            >
                              <div className={styles.rankInfo}>
                                <div className={`${styles.rankName} mono`}>
                                  {c.clientIp}
                                  {clientNames[c.clientIp] && <><span className={styles.clientNameSep}>·</span><span className={styles.clientName}>{clientNames[c.clientIp]}</span></>}
                                </div>
                                <div className={styles.rankMeta}>{formatRelative(c.lastSeen)}</div>
                              </div>
                              <span className={styles.rankCount}>{c.queryCount.toLocaleString()}</span>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>
                  )}
                </>
              )}
            </Card>

            {/* Clients */}
            <Card title="Top Clients">
              {!topClients?.items.length ? (
                <div className={styles.noData}>No clients</div>
              ) : (
                <>
                  <div className={styles.rankList}>
                    {topClients.items.map((c, i) => {
                      const key = (c.addresses?.length ? c.addresses : [c.clientIp]).join(',');
                      const extra = (c.addresses?.length ?? 1) - 1;
                      return (
                      <div
                        key={key}
                        className={`${styles.rankItem} ${selectedClient === key ? styles.selected : ''}`}
                        onClick={() => selectClient(selectedClient === key ? null : key)}
                        title={c.addresses?.join('\n')}
                      >
                        <span className={styles.rankNum}>{i + 1}</span>
                        {clientIconMap[c.clientIp] && <DeviceIcon icon={clientIconMap[c.clientIp]} size={14} />}
                        <div className={styles.rankInfo}>
                          <div className={`${styles.rankName} mono`}>{c.clientIp}{clientNames[c.clientIp] && <><span className={styles.clientNameSep}>·</span><span className={styles.clientName}>{clientNames[c.clientIp]}</span></>}</div>
                          <div className={styles.rankMeta}>{c.domainCount} domain{c.domainCount !== 1 ? 's' : ''}{extra > 0 && <> · +{extra} address{extra !== 1 ? 'es' : ''}</>} · {formatRelative(c.lastSeen)}</div>
                        </div>
                        <div className={styles.rankBar}>
                          <div className={styles.rankBarFill} style={{ width: `${Math.round((c.queryCount / maxClientCount) * 100)}%` }} />
                        </div>
                        <span className={styles.rankCount}>{c.queryCount.toLocaleString()}</span>
                      </div>
                      );
                    })}
                  </div>

                  {/* Client drill-down */}
                  {selectedClient && clientDomains && (
                    <div style={{ marginTop: 16, borderTop: '1px solid var(--border-default)', paddingTop: 12 }}>
                      <div className={styles.detailHeader}>
                        <MdiIcon path={mdiAccount} size={14} />
                        Domains queried by <span className={styles.detailTitle}>{selectedClientLabel}</span>
                      </div>
                      {clientDomains.length === 0 ? (
                        <div className={styles.noData}>No domain data</div>
                      ) : (
                        <div className={styles.rankList}>
                          {(clientDomains as DnsClientDomainDto[]).map(d => {
                            const faviconDomains = buildFaviconDomains(d.domain, null);
                            return (
                              <div key={d.domain} className={styles.rankItem}
                                onClick={() => selectDomain(d.domain)}
                              >
                                {faviconDomains.length > 0 && (
                                  <FaviconImg
                                    domain={faviconDomains[0]}
                                    fallbackDomains={faviconDomains.slice(1)}
                                    size={14}
                                    className={styles.favicon}
                                  />
                                )}
                                <div className={styles.rankInfo}>
                                  <div className={styles.rankName}>{d.domain}</div>
                                  <div className={styles.rankMeta}>
                                    <QueryTypeBadge type={d.topQueryType} /> · {formatRelative(d.lastSeen)} <DomainInfoBadge domain={d.domain} />
                                  </div>
                                </div>
                                <span className={styles.rankCount}>{d.queryCount.toLocaleString()}</span>
                              </div>
                            );
                          })}
                        </div>
                      )}
                    </div>
                  )}
                </>
              )}
            </Card>
          </div>

          {/* ── Query Log ── */}
          <div ref={queryLogRef}><Card title={selectedClient ? `Query log — ${selectedClientLabel}` : 'Query Log'}>
            <div className={styles.toolbar}>
              <div className={styles.searchWrap}>
                <MdiIcon path={mdiMagnify} size={14} className={styles.searchIcon} />
                <input
                  className={styles.searchInput}
                  placeholder="Filter by domain…"
                  value={queryFilter}
                  onChange={e => setQueryFilter(e.target.value)}
                />
              </div>
              {selectedClient && (
                <button className={styles.pageBtn} onClick={() => selectClient(null)}>
                  {selectedClientIp && clientNames[selectedClientIp]
                    ? <>× {clientNames[selectedClientIp]} <span className={styles.filterIp}>({selectedClientIp}{selectedAddressCount > 1 ? ` +${selectedAddressCount - 1}` : ''})</span></>
                    : <>× {selectedClientIp}{selectedAddressCount > 1 ? ` +${selectedAddressCount - 1}` : ''}</>}
                </button>
              )}
            </div>

            {queriesLoading ? (
              <div className={styles.loading}>Loading…</div>
            ) : (
              <>
                <table className={styles.table}>
                  <thead>
                    <tr>
                      <th>Time</th>
                      <th>Client</th>
                      <th>Domain</th>
                      <th>Category</th>
                      <th>Type</th>
                    </tr>
                  </thead>
                  <tbody>
                    {queries?.items.length === 0 ? (
                      <tr className={styles.emptyRow}><td colSpan={5}>No queries match the current filter</td></tr>
                    ) : queries?.items.map(q => {
                      const faviconDomains = buildFaviconDomains(q.domain, null);
                      const qCat = resolveCategory(q.domain);
                      return (
                        <tr key={q.id}>
                          <td className={styles.mono}>{formatRelative(q.timestamp)}</td>
                          <td>
                            <span
                              className={`${styles.mono} ${styles.clickable}`}
                              onClick={() => selectClient(q.clientIp)}
                            >
                              {q.clientIp}
                              {clientNames[q.clientIp] && <><span className={styles.clientNameSep}>·</span><span className={styles.clientName}>{clientNames[q.clientIp]}</span></>}
                            </span>
                          </td>
                          <td>
                            <span className={styles.domainCell}>
                              {faviconDomains.length > 0 && (
                                <FaviconImg
                                  domain={faviconDomains[0]}
                                  fallbackDomains={faviconDomains.slice(1)}
                                  size={14}
                                  className={styles.favicon}
                                />
                              )}
                              <span
                                className={styles.clickable}
                                onClick={() => selectDomain(q.domain)}
                              >{q.domain}</span>
                            </span>
                          </td>
                          <td>
                            {qCat ? (
                              <span className={styles.categoryBadgeCell} style={{ background: qCat.color + '22', color: qCat.color, borderColor: qCat.color + '44' }}>
                                {qCat.name}
                              </span>
                            ) : (
                              <span className={styles.uncategorized}>—</span>
                            )}
                          </td>
                          <td><QueryTypeBadge type={q.queryType} /></td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>

                {/* Pagination */}
                {queries && queries.totalCount > PAGE_SIZE && (
                  <div className={styles.pagination}>
                    <button className={styles.pageBtn} disabled={queryPage <= 1} onClick={() => setQueryPage(p => p - 1)}>
                      <MdiIcon path={mdiChevronLeft} size={14} /> Prev
                    </button>
                    <span className={styles.pageInfo}>Page {queryPage} of {totalQueryPages} ({queries.totalCount.toLocaleString()} total)</span>
                    <button className={styles.pageBtn} disabled={queryPage >= totalQueryPages} onClick={() => setQueryPage(p => p + 1)}>
                      Next <MdiIcon path={mdiChevronRight} size={14} />
                    </button>
                  </div>
                )}
              </>
            )}
          </Card></div>
        </>
      )}
    </div>
  );
}
