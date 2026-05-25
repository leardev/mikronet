import { useState, useEffect, useRef } from 'react';
import { useQuery } from '@tanstack/react-query';
import {
  api,
  type DnsTopDomainDto,
  type DnsTopClientDto,
  type DnsDomainClientDto,
  type DnsClientDomainDto,
} from '../api';
import { Card, StatCard, SkeletonStatRow } from '../components/ui';
import { PageHeader } from '../components/PageHeader';
import { TimeRangeSelector, DEFAULT_HOURS } from '../components/TimeRangeSelector';
import { MdiIcon } from '../components/MdiIcon';
import { FaviconImg } from '../components/AppIcons';
import { buildFaviconDomains } from '../utils';
import { mdiDns, mdiMagnify, mdiAccount, mdiEarth, mdiChevronRight, mdiChevronLeft } from '@mdi/js';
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
      {data.asName && <span className={styles.asnName}>{data.asName}</span>}
    </span>
  );
}

export function DnsPage() {
  const [hours, setHours] = useState(DEFAULT_HOURS);
  const [selectedDomain, setSelectedDomain] = useState<DnsTopDomainDto | null>(null);
  const [selectedClient, setSelectedClient] = useState<DnsTopClientDto | null>(null);
  const [queryPage, setQueryPage] = useState(1);
  const [domainPage, setDomainPage] = useState(1);
  const queryLogRef = useRef<HTMLDivElement>(null);
  const [queryFilter, setQueryFilter] = useState('');
  const [debouncedFilter, setDebouncedFilter] = useState('');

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

  const { data: queries, isLoading: queriesLoading } = useQuery({
    queryKey: ['dns-queries', hours, queryPage, debouncedFilter, selectedClient?.clientIp],
    queryFn: () => api.getDnsQueries({
      hours,
      page: queryPage,
      pageSize: PAGE_SIZE,
      domain: debouncedFilter || undefined,
      client: selectedClient?.clientIp,
    }),
    refetchInterval: 15_000,
  });

  const { data: domainClients } = useQuery({
    queryKey: ['dns-domain-clients', selectedDomain?.domain, hours],
    queryFn: () => selectedDomain ? api.getDnsDomainClients(selectedDomain.domain, hours) : null,
    enabled: !!selectedDomain,
  });

  const { data: clientDomains } = useQuery({
    queryKey: ['dns-client-domains', selectedClient?.clientIp, hours],
    queryFn: () => selectedClient ? api.getDnsClientDomains(selectedClient.clientIp, hours) : null,
    enabled: !!selectedClient,
  });

  const maxDomainCount = topDomains?.items[0]?.queryCount ?? 1;
  const maxClientCount = topClients?.items[0]?.queryCount ?? 1;
  const totalQueryPages = queries ? Math.ceil(queries.totalCount / PAGE_SIZE) : 1;
  const totalDomainPages = topDomains ? Math.ceil(topDomains.totalCount / DOMAINS_PAGE_SIZE) : 1;

  const noData = !statsLoading && (stats?.totalQueries ?? 0) === 0;

  return (
    <div className={styles.page}>
      <PageHeader title="DNS Analytics">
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
              ) : !topDomains?.items.length ? (
                <div className={styles.noData}>No domains</div>
              ) : (
                <>
                  <div className={styles.rankList}>
                    {topDomains.items.map((d, i) => {
                        const faviconDomains = buildFaviconDomains(d.domain, null);
                        return (
                      <div
                        key={d.domain}
                        className={`${styles.rankItem} ${selectedDomain?.domain === d.domain ? styles.selected : ''}`}
                        onClick={() => {
                          setSelectedDomain(prev => prev?.domain === d.domain ? null : d);
                          setSelectedClient(null);
                        }}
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
                          <div className={styles.rankName}>{d.domain}</div>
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
                        Clients querying <span className={styles.detailTitle}>{selectedDomain.domain}</span>
                      </div>
                      {domainClients.length === 0 ? (
                        <div className={styles.noData}>No client data</div>
                      ) : (
                        <div className={styles.rankList}>
                          {(domainClients as DnsDomainClientDto[]).map(c => (
                            <div key={c.clientIp} className={styles.rankItem}
                              onClick={() => {
                                setSelectedClient({ clientIp: c.clientIp, queryCount: c.queryCount, domainCount: 0, lastSeen: c.lastSeen });
                                setSelectedDomain(null);
                              }}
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
                    {topClients.items.map((c, i) => (
                      <div
                        key={c.clientIp}
                        className={`${styles.rankItem} ${selectedClient?.clientIp === c.clientIp ? styles.selected : ''}`}
                        onClick={() => {
                          setSelectedClient(prev => prev?.clientIp === c.clientIp ? null : c);
                          setSelectedDomain(null);
                        }}
                      >
                        <span className={styles.rankNum}>{i + 1}</span>
                        <div className={styles.rankInfo}>
                          <div className={`${styles.rankName} mono`}>{c.clientIp}{clientNames[c.clientIp] && <><span className={styles.clientNameSep}>·</span><span className={styles.clientName}>{clientNames[c.clientIp]}</span></>}</div>
                          <div className={styles.rankMeta}>{c.domainCount} domain{c.domainCount !== 1 ? 's' : ''} · {formatRelative(c.lastSeen)}</div>
                        </div>
                        <div className={styles.rankBar}>
                          <div className={styles.rankBarFill} style={{ width: `${Math.round((c.queryCount / maxClientCount) * 100)}%` }} />
                        </div>
                        <span className={styles.rankCount}>{c.queryCount.toLocaleString()}</span>
                      </div>
                    ))}
                  </div>

                  {/* Client drill-down */}
                  {selectedClient && clientDomains && (
                    <div style={{ marginTop: 16, borderTop: '1px solid var(--border-default)', paddingTop: 12 }}>
                      <div className={styles.detailHeader}>
                        <MdiIcon path={mdiAccount} size={14} />
                        Domains queried by <span className={styles.detailTitle}>{clientNames[selectedClient.clientIp] ?? selectedClient.clientIp}</span>
                      </div>
                      {clientDomains.length === 0 ? (
                        <div className={styles.noData}>No domain data</div>
                      ) : (
                        <div className={styles.rankList}>
                          {(clientDomains as DnsClientDomainDto[]).map(d => {
                            const faviconDomains = buildFaviconDomains(d.domain, null);
                            return (
                            <div key={d.domain} className={styles.rankItem}
                              onClick={() => {
                                setSelectedDomain({ domain: d.domain, queryCount: d.queryCount, clientCount: 0, lastSeen: d.lastSeen });
                                setSelectedClient(null);
                              }}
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
          <div ref={queryLogRef}><Card title={selectedClient ? `Query log — ${clientNames[selectedClient.clientIp] ?? selectedClient.clientIp}` : 'Query Log'}>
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
                <button className={styles.pageBtn} onClick={() => setSelectedClient(null)}>
                  {clientNames[selectedClient.clientIp]
                    ? <>× {clientNames[selectedClient.clientIp]} <span className={styles.filterIp}>({selectedClient.clientIp})</span></>
                    : <>× {selectedClient.clientIp}</>}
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
                      <th>Type</th>
                    </tr>
                  </thead>
                  <tbody>
                    {queries?.items.length === 0 ? (
                      <tr className={styles.emptyRow}><td colSpan={4}>No queries match the current filter</td></tr>
                    ) : queries?.items.map(q => {
                      const faviconDomains = buildFaviconDomains(q.domain, null);
                      return (
                      <tr key={q.id}>
                        <td className={styles.mono}>{formatRelative(q.timestamp)}</td>
                        <td>
                          <span
                            className={`${styles.mono} ${styles.clickable}`}
                            onClick={() => {
                              setSelectedClient({ clientIp: q.clientIp, queryCount: 0, domainCount: 0, lastSeen: q.timestamp });
                              setSelectedDomain(null);
                            }}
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
                              onClick={() => {
                                setSelectedDomain({ domain: q.domain, queryCount: 0, clientCount: 0, lastSeen: q.timestamp });
                                setSelectedClient(null);
                              }}
                            >{q.domain}</span>
                          </span>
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
