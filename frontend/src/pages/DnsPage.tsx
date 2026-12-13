import { useState, useEffect, useRef, useMemo, useCallback } from 'react';
import { useQuery, keepPreviousData } from '@tanstack/react-query';
import {
  api,
  type DnsDomainClientDto,
  type DnsClientDomainDto,
  type DnsScope,
  type DomainIntelResultDto,
} from '../api';
import { Card, StatCard, SkeletonStatRow, SkeletonTable, SearchInput, Pagination, Button, FilterChip, SegmentedControl, LoadError } from '../components/ui';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { Link } from 'react-router';
import { useIsAdmin } from '../components/device/shared';
import { useIsMobile } from '../hooks/useIsMobile';
import { usePrefersReducedMotion } from '../hooks/usePrefersReducedMotion';
import { useUrlState, useSetUrlState } from '../hooks/useUrlState';
import { TimeRangeSelector, useTimeRange } from '../components/TimeRangeSelector';
import { MdiIcon } from '../components/MdiIcon';
import { DestinationIcon, AsnIcon } from '../components/AppIcons';
import { ClientIcon } from '../components/ClientIcon';
import { formatRelative } from '../utils';
import { getDomainCategory, CATEGORIES } from '../domainCategories';
import { mdiTag, mdiDns } from '@mdi/js';
import styles from './DnsPage.module.css';

const PAGE_SIZE = 50;
const DOMAINS_PAGE_SIZE = 30;
/** Category chips and the category filter cover this many top domains (the API's largest page). */
const CATEGORY_SAMPLE = 200;
/** Category chips shown before "More". */
const VISIBLE_CHIPS = 8;
/** Domains per Cloudflare bulk lookup (the API's limit). */
const CF_BATCH = 100;

const SCOPES: { value: DnsScope; label: string }[] = [
  { value: 'internet', label: 'Internet' },
  { value: 'local', label: 'Local network' },
  { value: 'all', label: 'All' },
];

const EMPTY_DOMAINS: Record<DnsScope, string> = {
  internet: 'No internet lookups in this time range',
  local: 'No local lookups in this time range',
  all: 'No lookups in this time range',
};

function QueryTypeBadge({ type }: { type: string }) {
  const cls = type === 'A' ? styles.badgeA
    : type === 'AAAA' ? styles.badgeAAAA
      : type === 'MX' ? styles.badgeMX
        : type === 'TXT' ? styles.badgeTXT
          : '';
  return <span className={`${styles.badge} ${cls}`}>{type}</span>;
}

/** A page number that starts over at 1 whenever `resetKey` changes. */
function usePageFor(resetKey: string): [number, (page: number) => void] {
  const [state, setState] = useState({ key: resetKey, page: 1 });
  const setPage = useCallback((page: number) => setState({ key: resetKey, page }), [resetKey]);
  return [state.key === resetKey ? state.page : 1, setPage];
}

/** Category badge colours, tinted from one colour (a token or a category's hex) */
const badgeStyle = (color: string) => ({
  color,
  background: `color-mix(in srgb, ${color} 13%, transparent)`,
  borderColor: `color-mix(in srgb, ${color} 27%, transparent)`,
});

/** Scrolls a detail card into view when the selection that fills it sits elsewhere (stacked on mobile, or the query log). */
function revealCard(el: HTMLElement | null, smooth: boolean) {
  if (!el) return;
  const top = el.getBoundingClientRect().top;
  if (top < 0 || top > window.innerHeight - 120) el.scrollIntoView({ block: 'start', behavior: smooth ? 'smooth' : 'auto' });
}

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
  // A selected domain fills the clients card with its clients; a selected client fills the domains card
  // with its domains. Both can be set: then each card shows the other's details.
  const selectDomain = (domain: string | null) => setUrlState({ domain });
  const selectClient = (client: string | null) => setUrlState({ client });
  const domainsCardRef = useRef<HTMLDivElement>(null);
  const clientsCardRef = useRef<HTMLDivElement>(null);
  const reducedMotion = usePrefersReducedMotion();
  const isMobile = useIsMobile();
  const shownDomain = useRef(selectedDomain);
  const shownClient = useRef(selectedClient);
  useEffect(() => {
    if (selectedDomain && selectedDomain !== shownDomain.current) revealCard(clientsCardRef.current, !reducedMotion);
    shownDomain.current = selectedDomain;
  }, [selectedDomain, reducedMotion]);
  useEffect(() => {
    if (selectedClient && selectedClient !== shownClient.current) revealCard(domainsCardRef.current, !reducedMotion);
    shownClient.current = selectedClient;
  }, [selectedClient, reducedMotion]);
  // A merged device is selected by all of its addresses (comma-separated); its first address names it
  const selectedClientIp = selectedClient?.split(',')[0] ?? null;
  const selectedAddressCount = selectedClient ? selectedClient.split(',').length : 0;
  const queryLogRef = useRef<HTMLDivElement>(null);
  const [queryFilter, setQueryFilter] = useState('');
  const [debouncedFilter, setDebouncedFilter] = useState('');
  const [categoryFilter, setCategoryFilter] = useUrlState('category');
  const [scopeParam, setScope] = useUrlState<DnsScope>('scope', 'internet');
  const scope: DnsScope = SCOPES.find(o => o.value === scopeParam)?.value ?? 'internet';
  const [showAllChips, setShowAllChips] = useState(false);
  const isAdmin = useIsAdmin();

  // Debounce search input
  useEffect(() => {
    const t = setTimeout(() => setDebouncedFilter(queryFilter), 300);
    return () => clearTimeout(t);
  }, [queryFilter]);

  // Back to page 1 when the filter or the time range changes
  const [queryPage, setQueryPage] = usePageFor(`${hours}|${debouncedFilter}|${scope}|${selectedClient}`);
  const [domainPage, setDomainPage] = usePageFor(`${hours}|${scope}|${categoryFilter}`);

  // Scroll query log into view on page navigation (prevents scroll-to-top on page change)
  useEffect(() => {
    if (queryPage > 1) queryLogRef.current?.scrollIntoView({ behavior: 'smooth', block: 'start' });
  }, [queryPage]);

  const { data: stats, isLoading: statsLoading, error: statsError, refetch: refetchStats } = useQuery({
    queryKey: ['dns-stats', hours, scope],
    queryFn: () => api.getDnsStats(hours, scope),
    refetchInterval: 15_000,
  });
  // Nothing in this scope: is there no DNS data at all (show the setup), or only none of this kind?
  const { data: allStats } = useQuery({
    queryKey: ['dns-stats', hours, 'all'],
    queryFn: () => api.getDnsStats(hours, 'all'),
    enabled: scope !== 'all' && stats?.totalQueries === 0,
  });

  const { data: topDomains, isLoading: topDomainsLoading, error: topDomainsError, refetch: refetchTopDomains } = useQuery({
    queryKey: ['dns-top-domains', hours, domainPage, scope],
    queryFn: () => api.getDnsTopDomains(hours, domainPage, DOMAINS_PAGE_SIZE, undefined, scope),
    refetchInterval: 30_000,
    placeholderData: keepPreviousData,
  });

  const { data: topClients, error: topClientsError, refetch: refetchTopClients } = useQuery({
    queryKey: ['dns-top-clients', hours, scope],
    queryFn: () => api.getDnsTopClients(hours, scope),
    refetchInterval: 30_000,
  });

  const { data: clientNames = {} } = useQuery({
    queryKey: ['dns-client-names'],
    queryFn: () => api.getDnsClientNames(),
    staleTime: 60_000,
  });
  const selectedClientLabel = selectedClientIp ? (clientNames[selectedClientIp] ?? selectedClientIp) : null;

  const { data: queries, isLoading: queriesLoading, error: queriesError, refetch: refetchQueries } = useQuery({
    queryKey: ['dns-queries', hours, queryPage, debouncedFilter, selectedClient, scope],
    queryFn: () => api.getDnsQueries({
      hours,
      page: queryPage,
      pageSize: PAGE_SIZE,
      domain: debouncedFilter || undefined,
      client: selectedClient ?? undefined,
      scope,
    }),
    refetchInterval: 15_000,
  });

  const { data: domainClients, error: domainClientsError, refetch: refetchDomainClients } = useQuery({
    queryKey: ['dns-domain-clients', selectedDomain, hours],
    queryFn: () => selectedDomain ? api.getDnsDomainClients(selectedDomain, hours) : null,
    enabled: !!selectedDomain,
  });

  const { data: clientDomains, error: clientDomainsError, refetch: refetchClientDomains } = useQuery({
    queryKey: ['dns-client-domains', selectedClient, hours, scope],
    queryFn: () => selectedClient ? api.getDnsClientDomains(selectedClient, hours, scope) : null,
    enabled: !!selectedClient,
  });

  // The top domains the category chips and the category filter work on
  const { data: sampleDomains, isLoading: sampleLoading, error: sampleError, refetch: refetchSample } = useQuery({
    queryKey: ['dns-all-domains-categories', hours, scope],
    queryFn: () => api.getDnsTopDomains(hours, 1, CATEGORY_SAMPLE, undefined, scope),
    staleTime: 60_000,
    placeholderData: keepPreviousData,
  });

  // Cloudflare categories (enriching the local fallback) for those and the visible page
  const categoryDomains = useMemo(
    () => [...new Set([...(sampleDomains?.items ?? []), ...(topDomains?.items ?? [])].map(d => d.domain))].sort(),
    [sampleDomains?.items, topDomains?.items],
  );
  const { data: cfCategories } = useQuery({
    queryKey: ['cf-domain-categories', categoryDomains],
    queryFn: async () => {
      const batches: string[][] = [];
      for (let i = 0; i < categoryDomains.length; i += CF_BATCH) batches.push(categoryDomains.slice(i, i + CF_BATCH));
      const results = await Promise.all(batches.map(b => api.getDomainCategories(b)));
      return Object.assign({}, ...results) as Record<string, DomainIntelResultDto>;
    },
    enabled: categoryDomains.length > 0,
    staleTime: 60_000,
    placeholderData: keepPreviousData,
  });

  // Resolve category: prefer Cloudflare API result, fall back to local
  const resolveCategory = useCallback((domain: string): { name: string; color: string } | null => {
    const cfResult = cfCategories?.[domain.toLowerCase()];
    // A security verdict outranks what the site is about
    const risk = cfResult?.riskTypes?.[0];
    if (risk) return { name: risk.name, color: 'var(--color-error)' };
    if (cfResult && cfResult.categories.length > 0) {
      const cat = cfResult.categories[0];
      // Map Cloudflare category to a local color if available, otherwise use a default
      const localMatch = Object.values(CATEGORIES).find(c => c.name === cat.name);
      return { name: cat.name, color: localMatch?.color ?? 'var(--color-primary)' };
    }
    // Fall back to local static map
    const local = getDomainCategory(domain);
    return local ? { name: local.name, color: local.color } : null;
  }, [cfCategories]);

  // Category key of each sampled domain, the chips with their domain counts, and the filter's matches
  const categoryKeyOf = useCallback((domain: string): string | null => {
    const name = resolveCategory(domain)?.name;
    return name ? Object.entries(CATEGORIES).find(([, v]) => v.name === name)?.[0] ?? null : null;
  }, [resolveCategory]);
  const sampleItems = sampleDomains?.items;
  const categoryCounts = useMemo(() => {
    const counts = new Map<string, number>();
    for (const d of sampleItems ?? []) {
      const key = categoryKeyOf(d.domain);
      if (key) counts.set(key, (counts.get(key) ?? 0) + 1);
    }
    return [...counts.entries()].sort((a, b) => b[1] - a[1] || CATEGORIES[a[0]].name.localeCompare(CATEGORIES[b[0]].name));
  }, [sampleItems, categoryKeyOf]);
  const activeCategory = categoryFilter && CATEGORIES[categoryFilter] ? categoryFilter : null;
  const categoryMatches = useMemo(
    () => (activeCategory ? (sampleItems ?? []).filter(d => categoryKeyOf(d.domain) === activeCategory) : []),
    [activeCategory, sampleItems, categoryKeyOf],
  );
  // The selected chip stays visible, even with no domains or behind "More"
  // On phones the chips scroll sideways, so all of them are there without a "More" toggle
  const chips = showAllChips || isMobile ? [...categoryCounts] : categoryCounts.slice(0, VISIBLE_CHIPS);
  if (activeCategory && !chips.some(([k]) => k === activeCategory)) {
    chips.push([activeCategory, categoryCounts.find(([k]) => k === activeCategory)?.[1] ?? 0]);
  }
  const hiddenChips = isMobile ? 0 : categoryCounts.length - VISIBLE_CHIPS;

  const domainRows = activeCategory
    ? categoryMatches.slice((domainPage - 1) * DOMAINS_PAGE_SIZE, domainPage * DOMAINS_PAGE_SIZE)
    : topDomains?.items ?? [];
  const domainsLoading = activeCategory ? sampleLoading : topDomainsLoading;
  const domainsError = activeCategory ? !sampleDomains && sampleError : !topDomains && topDomainsError;
  const maxDomainCount = domainRows[0]?.queryCount ?? 1;
  const maxClientCount = topClients?.items[0]?.queryCount ?? 1;
  const totalQueryPages = queries ? Math.ceil(queries.total / PAGE_SIZE) : 1;
  const totalDomainPages = Math.max(1, Math.ceil((activeCategory ? categoryMatches.length : topDomains?.total ?? 0) / DOMAINS_PAGE_SIZE));

  const totalAllScopes = scope === 'all' || (stats?.totalQueries ?? 0) > 0 ? stats?.totalQueries : allStats?.totalQueries;
  const noData = !statsLoading && totalAllScopes === 0;

  return (
    <div className={styles.page}>
      <PageHeader title="DNS" icon={mdiDns} subtitle="Queries resolved by the router">
        <TimeRangeSelector value={hours} onChange={setHours} />
        <RefreshButton queryKeys={['dns-stats', 'dns-top-domains', 'dns-all-domains-categories', 'dns-top-clients', 'dns-queries', 'dns-domain-clients', 'dns-client-domains']} />
      </PageHeader>

      <div className={styles.scopeBar}>
        <SegmentedControl aria-label="Lookups" options={SCOPES} value={scope} onChange={setScope} />
        <span className={styles.scopeHint}>
          {scope === 'internet' && 'Lookups for names outside your network.'}
          {scope === 'local' && <>Lookups for your network&apos;s names: single-label names, names ending in .lan, .local or .arpa, and the {isAdmin ? <Link to="/settings?tab=traffic">local domains in Settings</Link> : 'local domains set in Settings'}.</>}
          {scope === 'all' && 'Every lookup the router answered.'}
        </span>
      </div>

      {/* ── Stats ── */}
      {statsError && !stats ? (
        <Card><LoadError what="DNS lookups" error={statsError} onRetry={() => void refetchStats()} /></Card>
      ) : (
      <div className={`${styles.stats} stat-strip`}>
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
      )}

      {statsError && !stats ? null : noData ? (
        <Card title="RouterOS Configuration">
          <div className={styles.configBox}>
            <div className={styles.configTitle}>No DNS data yet. Set up RouterOS to send its DNS log here:</div>
            <p>Add a remote logging action and log the DNS topic to it:</p>
            <p><code>/system logging action add name=remote-dns target=remote remote=YOUR_SERVER_IP remote-port=5353</code></p>
            <p><code>/system logging add topics=dns action=remote-dns</code></p>
            <p>
              Replace <code>YOUR_SERVER_IP</code> with this server&apos;s address. The router must reach UDP port 5353 on it; if Docker
              publishes the port under another number, use that number for <code>remote-port</code>.
            </p>
          </div>
        </Card>
      ) : (
        <>
          {/* ── Category Filters ── */}
          {/* The category filter applies to the top domains, which a selected client's domains replace */}
          {chips.length > 0 && !selectedClient && (<>
            <div className={styles.categoryFilters} role="group" aria-label="Category">
              <MdiIcon path={mdiTag} size={13} className={styles.categoryIcon} />
              <FilterChip active={!activeCategory} onClick={() => setCategoryFilter(null)}>
                All
              </FilterChip>
              {chips.map(([key, count]) => {
                const cat = CATEGORIES[key];
                return (
                  <FilterChip
                    key={key}
                    active={activeCategory === key}
                    color={cat.color}
                    onClick={() => setCategoryFilter(activeCategory === key ? null : key)}
                    aria-label={`${cat.name}, ${count} domain${count !== 1 ? 's' : ''}`}
                  >
                    <span className={styles.categoryDot} style={{ background: cat.color }} />
                    {cat.name}
                    <span className={styles.chipCount} title="Domains in this category">{count}</span>
                  </FilterChip>
                );
              })}
              {hiddenChips > 0 && (
                <FilterChip aria-expanded={showAllChips} onClick={() => setShowAllChips(v => !v)}>
                  {showAllChips ? 'Fewer' : `${hiddenChips} more`}
                </FilterChip>
              )}
            </div>
            {(sampleDomains?.total ?? 0) > CATEGORY_SAMPLE && (
              <p className={styles.chipNote}>Categories and their counts cover the top {CATEGORY_SAMPLE} domains.</p>
            )}
          </>)}

          {/* ── Top Domains & Top Clients: picking one side shows its details on the other ── */}
          <div className={styles.columns}>
            {/* Domains, or the selected client's domains */}
            <div ref={domainsCardRef} className={styles.cardSlot}>
            {selectedClient ? (
              <Card
                title={<>Domains queried by <span className={styles.detailTitle}>{selectedClientLabel}</span></>}
                actions={<Button variant="secondary" size="small" onClick={() => selectClient(null)}>Show top domains</Button>}
              >
                {clientDomainsError && !clientDomains ? (
                  <LoadError what="domains" error={clientDomainsError} onRetry={() => void refetchClientDomains()} />
                ) : !clientDomains ? (
                  <SkeletonTable cols={2} rows={8} />
                ) : clientDomains.length === 0 ? (
                  <div className={styles.noData}>{EMPTY_DOMAINS[scope]}</div>
                ) : (
                  <div className={styles.rankList}>
                    {(clientDomains as DnsClientDomainDto[]).map(d => (
                      <button
                        type="button"
                        key={d.domain}
                        aria-pressed={selectedDomain === d.domain}
                        className={`${styles.rankItem} ${selectedDomain === d.domain ? styles.selected : ''}`}
                        onClick={() => selectDomain(selectedDomain === d.domain ? null : d.domain)}
                      >
                        <DestinationIcon domain={d.domain} size={14} className={styles.favicon} />
                        <span className={styles.rankInfo}>
                          <span className={styles.rankName}>{d.domain}</span>
                          <span className={styles.rankMeta}>
                            <QueryTypeBadge type={d.topQueryType} /> · {formatRelative(d.lastSeen)} <DomainInfoBadge domain={d.domain} />
                          </span>
                        </span>
                        <span className={styles.rankBar}>
                          <span className={styles.rankBarFill} style={{ width: `${Math.round((d.queryCount / (clientDomains[0]?.queryCount || 1)) * 100)}%` }} />
                        </span>
                        <span className={styles.rankCount}>{d.queryCount.toLocaleString()}</span>
                      </button>
                    ))}
                  </div>
                )}
              </Card>
            ) : (
              <Card
                title="Top Domains"
                actions={
                  <Pagination compact page={domainPage} totalPages={totalDomainPages} onChange={setDomainPage} />
                }
              >
                {domainsLoading ? (
                  <SkeletonTable cols={2} rows={8} />
                ) : domainsError ? (
                  <LoadError what="domains" error={domainsError} onRetry={() => void (activeCategory ? refetchSample() : refetchTopDomains())} />
                ) : !domainRows.length ? (
                  <div className={styles.noData}>{activeCategory ? 'No domains in this category' : EMPTY_DOMAINS[scope]}</div>
                ) : (
                  <div className={styles.rankList}>
                    {domainRows.map((d, i) => {
                      const domainCat = resolveCategory(d.domain);
                      return (
                        <button
                          type="button"
                          key={d.domain}
                          aria-pressed={selectedDomain === d.domain}
                          className={`${styles.rankItem} ${selectedDomain === d.domain ? styles.selected : ''}`}
                          onClick={() => selectDomain(selectedDomain === d.domain ? null : d.domain)}
                        >
                          <span className={styles.rankNum}>{(domainPage - 1) * DOMAINS_PAGE_SIZE + i + 1}</span>
                          <DestinationIcon domain={d.domain} size={14} className={styles.favicon} />
                          <span className={styles.rankInfo}>
                            <span className={styles.rankName}>
                              {d.domain}
                              {domainCat && (
                                <span className={styles.categoryBadge} style={badgeStyle(domainCat.color)}>
                                  {domainCat.name}
                                </span>
                              )}
                            </span>
                            <span className={styles.rankMeta}>
                              {d.clientCount} client{d.clientCount !== 1 ? 's' : ''} · {formatRelative(d.lastSeen)} <DomainInfoBadge domain={d.domain} />
                            </span>
                          </span>
                          <span className={styles.rankBar}>
                            <span className={styles.rankBarFill} style={{ width: `${Math.round((d.queryCount / maxDomainCount) * 100)}%` }} />
                          </span>
                          <span className={styles.rankCount}>{d.queryCount.toLocaleString()}</span>
                        </button>
                      );
                    })}
                  </div>
                )}
              </Card>
            )}

            </div>

            {/* Clients, or the selected domain's clients */}
            <div ref={clientsCardRef} className={styles.cardSlot}>
            {selectedDomain ? (
              <Card
                title={<>Clients querying <span className={styles.detailTitle}>{selectedDomain}</span></>}
                actions={<Button variant="secondary" size="small" onClick={() => selectDomain(null)}>Show top clients</Button>}
              >
                {domainClientsError && !domainClients ? (
                  <LoadError what="clients" error={domainClientsError} onRetry={() => void refetchDomainClients()} />
                ) : !domainClients ? (
                  <SkeletonTable cols={2} rows={4} />
                ) : domainClients.length === 0 ? (
                  <div className={styles.noData}>No lookups of this domain in this time range</div>
                ) : (
                  <div className={styles.rankList}>
                    {(domainClients as DnsDomainClientDto[]).map(c => (
                      <button
                        type="button"
                        key={c.clientIp}
                        aria-pressed={selectedClient === c.clientIp}
                        className={`${styles.rankItem} ${selectedClient === c.clientIp ? styles.selected : ''}`}
                        onClick={() => selectClient(selectedClient === c.clientIp ? null : c.clientIp)}
                      >
                        <ClientIcon ip={c.clientIp} hostname={clientNames[c.clientIp]} size={14} />
                        <span className={styles.rankInfo}>
                          <span className={clientNames[c.clientIp] ? styles.rankName : `${styles.rankName} mono`}>{clientNames[c.clientIp] ?? c.clientIp}</span>
                          <span className={styles.rankMeta}>{clientNames[c.clientIp] && <><span className="mono">{c.clientIp}</span> · </>}{formatRelative(c.lastSeen)}</span>
                        </span>
                        <span className={styles.rankBar}>
                          <span className={styles.rankBarFill} style={{ width: `${Math.round((c.queryCount / (domainClients[0]?.queryCount || 1)) * 100)}%` }} />
                        </span>
                        <span className={styles.rankCount}>{c.queryCount.toLocaleString()}</span>
                      </button>
                    ))}
                  </div>
                )}
              </Card>
            ) : (
              <Card title="Top Clients">
                {topClientsError && !topClients ? (
                  <LoadError what="clients" error={topClientsError} onRetry={() => void refetchTopClients()} />
                ) : !topClients?.items.length ? (
                  <div className={styles.noData}>{EMPTY_DOMAINS[scope]}</div>
                ) : (
                  <div className={styles.rankList}>
                    {topClients.items.map((c, i) => {
                      const key = (c.addresses?.length ? c.addresses : [c.clientIp]).join(',');
                      const extra = (c.addresses?.length ?? 1) - 1;
                      return (
                        <button
                          type="button"
                          key={key}
                          aria-pressed={selectedClient === key}
                          className={`${styles.rankItem} ${selectedClient === key ? styles.selected : ''}`}
                          onClick={() => selectClient(selectedClient === key ? null : key)}
                          title={c.addresses?.join('\n')}
                        >
                          <span className={styles.rankNum}>{i + 1}</span>
                          <ClientIcon ip={c.clientIp} hostname={clientNames[c.clientIp]} size={14} />
                          <span className={styles.rankInfo}>
                            {/* The name leads, as everywhere else; the address moves to the second line */}
                            <span className={clientNames[c.clientIp] ? styles.rankName : `${styles.rankName} mono`}>{clientNames[c.clientIp] ?? c.clientIp}</span>
                            <span className={styles.rankMeta}>{clientNames[c.clientIp] && <><span className="mono">{c.clientIp}</span> · </>}{c.domainCount} domain{c.domainCount !== 1 ? 's' : ''}{extra > 0 && <> · +{extra} address{extra !== 1 ? 'es' : ''}</>} · {formatRelative(c.lastSeen)}</span>
                          </span>
                          <span className={styles.rankBar}>
                            <span className={styles.rankBarFill} style={{ width: `${Math.round((c.queryCount / maxClientCount) * 100)}%` }} />
                          </span>
                          <span className={styles.rankCount}>{c.queryCount.toLocaleString()}</span>
                        </button>
                      );
                    })}
                  </div>
                )}
              </Card>
            )}
            </div>
          </div>

          {/* ── Query Log ── */}
          <div ref={queryLogRef}><Card title={selectedClient ? `Query log — ${selectedClientLabel}` : 'Query Log'}>
            <div className={styles.toolbar}>
              <SearchInput
                className={styles.searchInput}
                placeholder="Filter by domain…"
                value={queryFilter}
                onChange={setQueryFilter}
              />
              {selectedClient && (
                <Button variant="secondary" size="small" onClick={() => selectClient(null)}>
                  {selectedClientIp && clientNames[selectedClientIp]
                    ? <>× {clientNames[selectedClientIp]} <span className={styles.filterIp}>({selectedClientIp}{selectedAddressCount > 1 ? ` +${selectedAddressCount - 1}` : ''})</span></>
                    : <>× {selectedClientIp}{selectedAddressCount > 1 ? ` +${selectedAddressCount - 1}` : ''}</>}
                </Button>
              )}
            </div>

            {queriesLoading ? (
              <SkeletonTable cols={5} rows={8} />
            ) : queriesError && !queries ? (
              <LoadError what="the query log" error={queriesError} onRetry={() => void refetchQueries()} />
            ) : (
              <>
                <div className={styles.tableWrap}>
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
                      const qCat = resolveCategory(q.domain);
                      return (
                        <tr key={q.id}>
                          <td className={styles.mono}>{formatRelative(q.timestamp)}</td>
                          <td>
                            <button
                              type="button"
                              className={`${styles.mono} ${styles.clickable}`}
                              onClick={() => selectClient(q.clientIp)}
                            >
                              <ClientIcon ip={q.clientIp} hostname={clientNames[q.clientIp]} size={14} className={styles.inlineClientIcon} />
                              {q.clientIp}
                              {clientNames[q.clientIp] && <><span className={styles.clientNameSep}>·</span><span className={styles.clientName}>{clientNames[q.clientIp]}</span></>}
                            </button>
                          </td>
                          <td>
                            <span className={styles.domainCell}>
                              <DestinationIcon domain={q.domain} size={14} className={styles.favicon} />
                              <button
                                type="button"
                                className={styles.clickable}
                                onClick={() => selectDomain(q.domain)}
                              >{q.domain}</button>
                            </span>
                          </td>
                          <td>
                            {qCat ? (
                              <span className={styles.categoryBadgeCell} style={badgeStyle(qCat.color)}>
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
                </div>

                {/* Pagination */}
                {queries && queries.total > PAGE_SIZE && (
                  <Pagination page={queryPage} totalPages={totalQueryPages} onChange={setQueryPage} summary={`${queries.total.toLocaleString()} total`} />
                )}
              </>
            )}
          </Card></div>
        </>
      )}
    </div>
  );
}
