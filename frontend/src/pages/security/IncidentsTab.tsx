import { useMemo, useState } from 'react';
import { Link } from 'react-router';
import { useMutation, useQuery, useQueryClient, keepPreviousData } from '@tanstack/react-query';
import { ResponsiveContainer, BarChart, Bar, XAxis, YAxis, CartesianGrid, Tooltip } from 'recharts';
import { mdiShieldCheckOutline, mdiCheck, mdiCheckAll, mdiBellOffOutline, mdiSwapHorizontal, mdiWeb } from '@mdi/js';
import { api, errorMessage, type IdsEvidenceDto, type IdsIncidentDto, type IdsIncidentFilter, type IdsRuleDto, type IdsSeverity, type IdsSuppressionSaveDto, type ServiceKey } from '../../api';
import { Card, StatCard, Button, Modal, EmptyState, SkeletonTable, SkeletonStatRow, SkeletonChart, SegmentedControl, SearchInput, Input, Pagination, LoadError, RowButton } from '../../components/ui';
import { DetailPanel } from '../../components/DetailPanel';
import { MobileList, MobileListRow, MobileFilters, Facts } from '../../components/MobileList';
import { useIsMobile } from '../../hooks/useIsMobile';
import { FilterCombobox } from '../../components/FilterCombobox';
import { ClientIcon } from '../../components/ClientIcon';
import { MdiIcon } from '../../components/MdiIcon';
import { useUrlState, useUrlArrayState, useUrlNumberState, useSetUrlState, useDetailSelection } from '../../hooks/useUrlState';
import { useToast } from '../../hooks/useToast';
import { LiveTimeAgo } from '../../components/device/shared';
import { formatBytes, formatDurationBetween } from '../../utils';
import styles from '../SecurityPage.module.css';
import { SeverityIcon } from './SeverityIcon';
import { MUTE_DURATIONS, formatDateTime, PUBLIC_MARK_HINT, clientLabel, clientText, peerText, usePublicService, useUndo } from './shared';

type StatusFilter = 'all' | 'open' | 'resolved';

const PAGE_SIZE = 50;

/** New incidents arrive as live events; polling only catches resolutions and hit counts. */
const FALLBACK_POLL_MS = 60_000;

/** Validated against both themes: red/amber/blue stay distinct under deuteranopia when stacked. */
// The same status colours as the severity badges and icons
const SERIES = { critical: 'var(--color-error)', warning: 'var(--color-warning)', info: 'var(--color-info)' };

/** Same filter the Connections page builds from a live detection, for jumping back to the flows. */
function connectionsLink(i: IdsIncidentDto): string {
  const params = new URLSearchParams();
  // A service is one address of a host; the other incidents are about all of its addresses
  const client = exposedService(i)?.client ?? i.clientKey;
  if (client) params.set('client', client);
  if (i.port !== null) params.set('dstPort', String(i.port));
  if (i.peerIp) params.set('destination', i.peerIp);
  // The flows behind an incident are usually idle or closed by now
  params.set('hideIdle', '0');
  return `/connections?${params.toString()}`;
}

/** The service an incident only reports as reachable or used: marking it as public answers the incident. */
function exposedService(i: IdsIncidentDto): ServiceKey | null {
  const reachable = i.ruleId === 'port-forward' || i.ruleId === 'inbound-transfer' || (i.ruleId === 'risky-port' && i.inbound);
  return reachable && i.clientIp && i.port !== null && i.protocol ? { client: i.clientIp, protocol: i.protocol, port: i.port } : null;
}

export function IncidentsTab({ hours, isAdmin }: { hours: number; isAdmin: boolean }) {
  const [severity, setSeverity] = useUrlState<IdsSeverity>('severity');
  const [status, setStatus] = useUrlState<StatusFilter>('status', 'all');
  const [ruleFilter, setRuleFilter] = useUrlArrayState('rule');
  const [client, setClient] = useUrlState('client');
  const [search, setSearch] = useUrlState('q');
  const [unackOnly, setUnackOnly] = useUrlState('unack');
  const [selectedId] = useUrlNumberState('incident');
  const setUrlState = useSetUrlState();
  const detail = useDetailSelection();
  const setSelectedId = (id: number | null) => {
    if (id === null) detail.close({ incident: null });
    else detail.open({ incident: String(id) });
  };
  const [page, setPage] = useState(1);
  const [expanded, setExpanded] = useState(false);
  const [searchDraft, setSearchDraft] = useState(search ?? '');
  // A link can change the search while the page is open
  const [prevSearch, setPrevSearch] = useState(search);
  if (search !== prevSearch) {
    setPrevSearch(search);
    setSearchDraft(search ?? '');
  }
  const isMobile = useIsMobile();
  const queryClient = useQueryClient();
  const toast = useToast();
  const undo = useUndo();

  const filter: IdsIncidentFilter = useMemo(() => ({
    hours,
    severity,
    rule: [...ruleFilter].sort(),
    client,
    status: status ?? 'all',
    unacknowledged: !!unackOnly,
    search,
  }), [hours, severity, ruleFilter, client, status, unackOnly, search]);

  // A changed filter starts over at page 1 (state-during-render, see useConnectionTracking)
  const filterKey = JSON.stringify(filter);
  const [lastFilterKey, setLastFilterKey] = useState(filterKey);
  if (filterKey !== lastFilterKey) {
    setLastFilterKey(filterKey);
    setPage(1);
  }

  const { data: summary, isLoading: summaryLoading } = useQuery({
    queryKey: ['ids', 'summary', hours],
    queryFn: () => api.getIdsSummary(hours),
    refetchInterval: FALLBACK_POLL_MS,
  });

  const { data: incidents, isLoading, error, refetch } = useQuery({
    queryKey: ['ids', 'incidents', filter, page],
    queryFn: () => api.getIdsIncidents(filter, page, PAGE_SIZE),
    refetchInterval: FALLBACK_POLL_MS,
    placeholderData: keepPreviousData,
  });

  const { data: rules } = useQuery({ queryKey: ['ids', 'rules'], queryFn: () => api.getIdsRules(), staleTime: 60_000 });

  const ackAll = useMutation({
    mutationFn: () => api.acknowledgeIdsIncidents(filter),
    onSuccess: ({ count, acknowledgedAt }) => {
      toast.success(`Acknowledged ${count} incident${count === 1 ? '' : 's'}`, count === 0 ? undefined : {
        label: 'Undo',
        onClick: () => undo(() => api.unacknowledgeIdsIncidents(acknowledgedAt)),
      });
      void queryClient.invalidateQueries({ queryKey: ['ids'] });
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const ruleOptions = useMemo(
    () => (rules ?? []).map(r => ({ value: r.id, label: r.title, sublabel: r.source })),
    [rules],
  );

  const timeline = useMemo(() => (summary?.timeline ?? []).map(b => ({
    ...b,
    label: new Date(b.time).toLocaleString(undefined, hours > 48
      ? { month: 'short', day: 'numeric' }
      : { hour: '2-digit', minute: '2-digit' }),
  })), [summary, hours]);

  const totalPages = Math.max(1, Math.ceil((incidents?.total ?? 0) / PAGE_SIZE));
  const hasFilters = !!severity || (status ?? 'all') !== 'all' || ruleFilter.size > 0 || !!client || !!search || !!unackOnly;

  function clearFilters() {
    setUrlState({ severity: null, status: null, rule: null, client: null, q: null, unack: null });
    setSearchDraft('');
  }

  // Without the summary its charts would claim that nothing happened
  const overview = (summary || summaryLoading) && (
      <div className={styles.overview}>
        <Card title="Incidents Over Time">
          {summaryLoading ? <SkeletonChart height={180} /> : timeline.length === 0 ? <div className={styles.chartEmpty} /> : (
            <ResponsiveContainer width="100%" height={180}>
              <BarChart data={timeline} margin={{ top: 4, right: 8, bottom: 0, left: -20 }}>
                <CartesianGrid strokeDasharray="3 3" stroke="var(--border-subtle)" vertical={false} />
                <XAxis dataKey="label" tick={{ fontSize: 11, fill: 'var(--text-tertiary)' }} interval="preserveStartEnd" minTickGap={24} />
                <YAxis allowDecimals={false} tick={{ fontSize: 11, fill: 'var(--text-tertiary)' }} />
                <Tooltip
                  cursor={{ fill: 'var(--bg-hover)' }}
                  contentStyle={{ background: 'var(--bg-elevated)', border: '1px solid var(--border-default)', borderRadius: 6, fontSize: 12 }}
                />
                <Bar dataKey="critical" name="Critical" stackId="s" fill={SERIES.critical} isAnimationActive={false} />
                <Bar dataKey="warning" name="Warning" stackId="s" fill={SERIES.warning} isAnimationActive={false} />
                <Bar dataKey="info" name="Info" stackId="s" fill={SERIES.info} radius={[2, 2, 0, 0]} isAnimationActive={false} />
              </BarChart>
            </ResponsiveContainer>
          )}
        </Card>
        <Card title="Top Rules">
          {summaryLoading ? <SkeletonTable cols={2} rows={5} /> : <TopList
            items={summary?.byRule ?? []}
            active={key => ruleFilter.has(key)}
            onSelect={key => setRuleFilter(ruleFilter.has(key) && ruleFilter.size === 1 ? new Set() : new Set([key]))}
          />}
        </Card>
        <Card title="Top Clients">
          {summaryLoading ? <SkeletonTable cols={2} rows={5} /> : <TopList
            items={summary?.byClient ?? []}
            active={key => client === key}
            onSelect={key => setClient(client === key ? null : key)}
          />}
        </Card>
      </div>
  );

  const searchForm = (
    <form
      className={styles.searchForm}
      onSubmit={e => { e.preventDefault(); setSearch(searchDraft.trim() || null); }}
    >
      <SearchInput
        className={styles.searchInput}
        placeholder="Search title, IP, domain…"
        value={searchDraft}
        onChange={v => { setSearchDraft(v); if (!v) setSearch(null); }}
        onBlur={() => setSearch(searchDraft.trim() || null)}
      />
    </form>
  );

  const filterCount = (severity ? 1 : 0) + ((status ?? 'all') !== 'all' ? 1 : 0) + (ruleFilter.size > 0 ? 1 : 0) + (unackOnly ? 1 : 0);

  return (
    <>
      {summaryLoading ? <SkeletonStatRow count={5} className={`${styles.stats} stat-strip`} /> : (
        <div className={`${styles.stats} stat-strip`}>
          <StatCard label="Open critical" value={<span className={summary?.openCritical ? styles.textCritical : ''}>{summary?.openCritical ?? '—'}</span>} />
          <StatCard label="Open warnings" value={<span className={summary?.openWarning ? styles.textWarning : ''}>{summary?.openWarning ?? '—'}</span>} />
          <StatCard label="Open info" value={summary?.openInfo ?? '—'} />
          <StatCard label="Unacknowledged" value={summary?.unacknowledged ?? '—'} />
          <StatCard label="Incidents in range" value={summary?.inRange ?? '—'} />
        </div>
      )}

      {/* Phones: the incident list first; the overview charts follow it */}
      {!isMobile && overview}
      <div className={styles.filterBar}>
        {isMobile && searchForm}
        <MobileFilters count={filterCount} onReset={clearFilters}>
        <SegmentedControl
          aria-label="Severity"
          value={severity}
          onChange={setSeverity}
          options={[{ value: null, label: 'All' }, { value: 'warning', label: 'Warning+' }, { value: 'critical', label: 'Critical' }]}
        />
        <SegmentedControl
          aria-label="Status"
          value={status ?? 'all'}
          onChange={setStatus}
          options={[{ value: 'all', label: 'All' }, { value: 'open', label: 'Open' }, { value: 'resolved', label: 'Resolved' }]}
        />
        <FilterCombobox label="Rules" options={ruleOptions} selected={ruleFilter} onChange={setRuleFilter} />
        {!isMobile && searchForm}
        <label className={styles.checkLabel}>
          <input type="checkbox" checked={!!unackOnly} onChange={e => setUnackOnly(e.target.checked ? '1' : null)} />
          Unacknowledged
        </label>
        </MobileFilters>
        {client && (
          <button className={styles.chip} onClick={() => setClient(null)} title="Remove client filter">
            Client: <span className="mono">{client}</span> ×
          </button>
        )}
        {hasFilters && !isMobile && <button className={styles.linkBtn} onClick={clearFilters}>Clear filters</button>}
        <span className={styles.spacer} />
        {isAdmin && (
          <Button size="small" variant="secondary" disabled={ackAll.isPending || !incidents?.total} onClick={() => ackAll.mutate()}>
            <MdiIcon path={mdiCheckAll} size={14} /> Acknowledge all shown
          </Button>
        )}
      </div>

      <div className={`${styles.split} ${selectedId !== null ? (expanded ? styles.splitExpanded : styles.splitOpen) : ''}`}>
        <Card>
          {isLoading ? <SkeletonTable cols={6} rows={8} /> : error && !incidents ? (
            <LoadError what="incidents" error={error} onRetry={() => void refetch()} />
          ) : (incidents?.items.length ?? 0) === 0 ? (
            <EmptyState
              icon={<MdiIcon path={mdiShieldCheckOutline} size={32} />}
              title={hasFilters ? 'No incidents match these filters' : 'No incidents in this time range'}
              description="Detections are recorded here as they happen. Open the Connections page for what is going on right now."
            />
          ) : (
            <>
              {isMobile ? (
                <MobileList label="Incidents">
                  {incidents!.items.map(i => (
                    <MobileListRow
                      key={i.id}
                      onClick={() => setSelectedId(i.id)}
                      leading={<SeverityIcon severity={i.severity} size={18} />}
                      title={<span className={i.acknowledgedAt ? styles.ackText : undefined}>{i.title}</span>}
                      titleSuffix={i.isOpen ? <span className={styles.liveBadge}>Active</span> : undefined}
                      subtitle={<Facts items={[clientText(i), peerText(i), i.inbound && i.clientName && i.clientIp]} />}
                      value={<LiveTimeAgo iso={i.lastSeenAt} />}
                      subValue={`${i.hitCount.toLocaleString()} hit${i.hitCount === 1 ? '' : 's'}`}
                    />
                  ))}
                </MobileList>
              ) : (
              <div className={styles.tableWrap}>
                <table className={styles.table}>
                  <thead>
                    <tr>
                      <th>Incident</th>
                      <th>Client</th>
                      <th>Peer</th>
                      <th>First seen</th>
                      <th>Last seen</th>
                      <th className={styles.right}>Hits</th>
                    </tr>
                  </thead>
                  <tbody>
                    {incidents!.items.map(i => (
                      <tr
                        key={i.id}
                        className={`${selectedId === i.id ? styles.selectedRow : ''} ${i.acknowledgedAt ? styles.ackRow : ''}`}
                        onClick={() => setSelectedId(selectedId === i.id ? null : i.id)}
                      >
                        <td className={styles.titleCell}>
                          <div className={styles.incTitle}>
                            <SeverityIcon severity={i.severity} />
                            <RowButton aria-expanded={selectedId === i.id} onClick={() => setSelectedId(selectedId === i.id ? null : i.id)}>{i.title}</RowButton>
                            {i.isOpen && <span className={styles.liveBadge}>Active</span>}
                          </div>
                          <div className={styles.incDetail}>{i.detail}</div>
                        </td>
                        <td>{clientText(i) ?? '—'}</td>
                        <td className="mono">{peerText(i) ?? '—'}</td>
                        <td title={i.firstSeenAt}>{formatDateTime(i.firstSeenAt)}</td>
                        <td title={i.lastSeenAt}><LiveTimeAgo iso={i.lastSeenAt} /></td>
                        <td className={styles.right}>{i.hitCount.toLocaleString()}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
              )}
              {totalPages > 1 && (
                <Pagination page={page} totalPages={totalPages} onChange={setPage} summary={`${incidents!.total.toLocaleString()} incidents`} />
              )}
            </>
          )}
        </Card>

        {selectedId !== null && (
          <IncidentPanel
            id={selectedId}
            rules={rules ?? []}
            isAdmin={isAdmin}
            expanded={expanded}
            onToggleExpand={() => setExpanded(e => !e)}
            onClose={() => setSelectedId(null)}
          />
        )}
      </div>
      {isMobile && overview}
    </>
  );
}

function TopList({ items, active, onSelect }: { items: { key: string; label: string; count: number }[]; active: (key: string) => boolean; onSelect: (key: string) => void }) {
  if (items.length === 0) return <div className={styles.muted}>Nothing in this range</div>;
  const max = Math.max(...items.map(i => i.count));
  return (
    <ul className={styles.topList}>
      {items.map(item => (
        <li key={item.key}>
          <button className={`${styles.topItem} ${active(item.key) ? styles.topItemActive : ''}`} onClick={() => onSelect(item.key)} title="Filter by this">
            <span className={styles.topLabel}>{item.label}</span>
            <span className={styles.topBar}><span style={{ width: `${(item.count / max) * 100}%` }} /></span>
            <span className={styles.topCount}>{item.count}</span>
          </button>
        </li>
      ))}
    </ul>
  );
}

// ── Incident detail ──

function IncidentPanel({ id, rules, isAdmin, expanded, onToggleExpand, onClose }: {
  id: number;
  rules: IdsRuleDto[];
  isAdmin: boolean;
  expanded: boolean;
  onToggleExpand: () => void;
  onClose: () => void;
}) {
  const queryClient = useQueryClient();
  const toast = useToast();
  const undo = useUndo();
  const [muting, setMuting] = useState(false);

  const { data, isLoading, error } = useQuery({
    queryKey: ['ids', 'incident', id],
    queryFn: () => api.getIdsIncident(id),
    refetchInterval: 15_000,
  });

  const ack = useMutation({
    mutationFn: () => api.acknowledgeIdsIncident(id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['ids'] });
      toast.success('Incident acknowledged', { label: 'Undo', onClick: () => undo(() => api.unacknowledgeIdsIncident(id)) });
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const setPublic = usePublicService();
  const incident = data?.incident;
  const exposed = incident && exposedService(incident);
  const rule = rules.find(r => r.id === incident?.ruleId);

  return (
    <DetailPanel
      title={incident ? <span className={styles.panelTitle}><SeverityIcon severity={incident.severity} /> {incident.title}</span> : 'Incident'}
      expanded={expanded}
      onToggleExpand={onToggleExpand}
      onClose={onClose}
    >
      {isLoading ? <SkeletonTable cols={2} rows={6} /> : error || !incident ? (
        <div className={styles.muted}>This incident no longer exists — it may have been purged by retention.</div>
      ) : (
        <div className={styles.panelBody}>
          <p className={styles.panelDetail}>{incident.detail}</p>

          <dl className={styles.facts}>
            <dt>Rule</dt>
            <dd title={rule?.description}>{incident.ruleTitle} <span className={styles.muted}>({incident.source})</span></dd>
            <dt>Status</dt>
            <dd>
              {incident.isOpen
                ? <span className={styles.liveBadge}>Active</span>
                : <>Resolved {formatDateTime(incident.resolvedAt!)}</>}
            </dd>
            <dt>First seen</dt>
            <dd>{formatDateTime(incident.firstSeenAt)}</dd>
            <dt>Last seen</dt>
            <dd>{formatDateTime(incident.lastSeenAt)} <span className={styles.muted}>({formatDurationBetween(incident.firstSeenAt, incident.lastSeenAt)})</span></dd>
            <dt>Observed</dt>
            <dd>{incident.hitCount.toLocaleString()}×{incident.peakMetric !== null && <span className={styles.muted}> · peak {incident.peakMetric.toLocaleString(undefined, { maximumFractionDigits: 1 })}</span>}</dd>
            {clientText(incident) && (
              <>
                <dt>Client</dt>
                <dd className={styles.clientValue}>
                  <ClientIcon mac={incident.clientMac} ip={incident.clientIp} hostname={incident.clientName} size={14} />
                  {incident.clientId !== null
                    ? <Link to={`/clients?client=${incident.clientId}`}>{clientText(incident)}</Link>
                    : clientText(incident)}
                  {incident.clientIp && incident.clientName && <span className={`mono ${styles.muted}`}> {incident.clientIp}</span>}
                </dd>
              </>
            )}
            {peerText(incident) && (
              <>
                <dt>Peer</dt>
                <dd className="mono">
                  {peerText(incident)}
                  {incident.peerDomain && incident.peerIp && <span className={styles.muted}> ({incident.peerIp})</span>}
                </dd>
              </>
            )}
            {incident.acknowledgedAt && (
              <>
                <dt>Acknowledged</dt>
                <dd>{formatDateTime(incident.acknowledgedAt)}{incident.acknowledgedBy && ` by ${incident.acknowledgedBy}`}</dd>
              </>
            )}
          </dl>

          <div className={styles.panelActions}>
            {incident.isOpen && incident.source === 'Connections' && (
              <Link to={connectionsLink(incident)} className={styles.actionLink}>
                <MdiIcon path={mdiSwapHorizontal} size={14} /> Show live flows
              </Link>
            )}
            {isAdmin && !incident.acknowledgedAt && (
              <Button size="small" variant="secondary" disabled={ack.isPending} onClick={() => ack.mutate()}>
                <MdiIcon path={mdiCheck} size={14} /> Acknowledge
              </Button>
            )}
            {exposed && incident.servicePublic && (
              <Link to={`/security?tab=services&service=${encodeURIComponent(`${exposed.client}|${exposed.protocol}|${exposed.port}`)}`} className={styles.actionLink}>
                <MdiIcon path={mdiWeb} size={14} /> Service is marked as public
              </Link>
            )}
            {isAdmin && exposed && !incident.servicePublic && (
              <Button size="small" variant="secondary" disabled={setPublic.isPending} onClick={() => setPublic.mutate({ ...exposed, host: clientLabel(incident)!, public: true })}>
                <MdiIcon path={mdiWeb} size={14} /> Mark service as public
              </Button>
            )}
            {isAdmin && (
              <Button size="small" variant="secondary" onClick={() => setMuting(true)}>
                <MdiIcon path={mdiBellOffOutline} size={14} /> Mute…
              </Button>
            )}
          </div>

          {isAdmin && exposed && !incident.servicePublic && <p className={styles.muted}>Is it meant to be public? {PUBLIC_MARK_HINT}</p>}

          <h4 className={styles.sectionLabel}>Evidence</h4>
          <EvidenceTable rows={data!.evidence} lastSeenAt={incident.lastSeenAt} />
        </div>
      )}
      {muting && incident && <MuteDialog incident={incident} onClose={() => setMuting(false)} />}
    </DetailPanel>
  );
}

const EVIDENCE_COLUMNS: { key: keyof IdsEvidenceDto | 'bytes'; label: string; mono?: boolean }[] = [
  { key: 'time', label: 'Time' },
  { key: 'clientIp', label: 'Client', mono: true },
  { key: 'peerIp', label: 'Peer', mono: true },
  { key: 'port', label: 'Port', mono: true },
  { key: 'protocol', label: 'Proto' },
  { key: 'domain', label: 'Domain' },
  { key: 'application', label: 'App' },
  { key: 'bytes', label: '↓ / ↑' },
  { key: 'state', label: 'State' },
  { key: 'country', label: 'Country' },
  { key: 'note', label: 'Note' },
];

function EvidenceTable({ rows, lastSeenAt }: { rows: IdsEvidenceDto[]; lastSeenAt: string }) {
  // Evidence mixes sources (flows, log lines, DNS queries); only show columns that carry data
  const columns = useMemo(() => EVIDENCE_COLUMNS.filter(c =>
    c.key === 'time' || rows.some(r => c.key === 'bytes' ? r.txBytes !== null || r.rxBytes !== null : r[c.key] !== null)), [rows]);
  // The evidence is that of the peak, which can be hours old: only leave its time out when it is current
  const sameTime = rows.length > 1 && rows.every(r => r.time === rows[0].time) && Date.parse(lastSeenAt) - Date.parse(rows[0].time) < 60_000;

  if (rows.length === 0) return <div className={styles.muted}>No evidence was captured.</div>;
  return (
    <div className={styles.tableWrap}>
      <table className={`${styles.table} ${styles.evidenceTable}`}>
        <thead>
          <tr>{columns.filter(c => !(sameTime && c.key === 'time')).map(c => <th key={c.key}>{c.label}</th>)}</tr>
        </thead>
        <tbody>
          {rows.map((r, idx) => (
            <tr key={idx}>
              {columns.filter(c => !(sameTime && c.key === 'time')).map(c => {
                let value: string;
                if (c.key === 'time') value = formatDateTime(r.time);
                else if (c.key === 'bytes') value = r.txBytes === null && r.rxBytes === null ? '—' : `${formatBytes(r.rxBytes ?? 0)} / ${formatBytes(r.txBytes ?? 0)}`;
                else value = r[c.key] === null ? '—' : String(r[c.key]);
                return <td key={c.key} className={`${c.mono ? 'mono' : ''} ${c.key === 'note' ? styles.noteCell : ''}`} title={c.key === 'note' ? value : undefined}>{value}</td>;
              })}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

type MuteScope = 'rule-address' | 'rule-client' | 'rule-peer' | 'client' | 'peer' | 'rule';

function MuteDialog({ incident, onClose }: { incident: IdsIncidentDto; onClose: () => void }) {
  const queryClient = useQueryClient();
  const toast = useToast();
  const client = incident.clientKey ?? incident.clientIp;
  const peer = incident.peerDomain ?? incident.peerIp;
  // Its hosts change, and it may be a load balancer's. That of a network device is the one worth watching
  const address = incident.ruleId === 'arp-conflict' && incident.clientIp
    && { id: 'rule-address', label: `"${incident.ruleTitle}" for the address ${incident.clientIp}` };
  const takeover = incident.severity === 'critical';
  const scopes = ([
    !takeover && address,
    client && { id: 'rule-client', label: `"${incident.ruleTitle}" for ${clientText(incident)}` },
    takeover && address,
    peer && { id: 'rule-peer', label: `"${incident.ruleTitle}" for ${peer}` },
    client && { id: 'client', label: `Every rule for ${clientText(incident)}` },
    peer && { id: 'peer', label: `Every rule for ${peer}` },
    { id: 'rule', label: `"${incident.ruleTitle}" everywhere (disables the rule)` },
  ].filter(Boolean)) as { id: MuteScope; label: string }[];
  const [scope, setScope] = useState<MuteScope>(scopes[0].id);
  const [duration, setDuration] = useState<number | null>(24 * 7);
  const [reason, setReason] = useState('');

  const create = useMutation({
    mutationFn: () => {
      const dto: IdsSuppressionSaveDto = {
        ruleIds: scope.startsWith('rule') ? [incident.ruleId] : [],
        clients: scope === 'rule-address' && incident.clientIp ? [incident.clientIp] : (scope === 'rule-client' || scope === 'client') && client ? [client] : [],
        peer: scope === 'rule-peer' || scope === 'peer' ? peer : null,
        reason: reason.trim() || null,
        durationHours: duration,
        acknowledgeOpen: true,
      };
      return api.createIdsSuppression(dto);
    },
    onSuccess: () => {
      toast.success('Muted');
      void queryClient.invalidateQueries({ queryKey: ['ids'] });
      void queryClient.invalidateQueries({ queryKey: ['ids-live'] });
      onClose();
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  return (
    <Modal
      open
      onClose={onClose}
      title="Mute detections"
      footer={
        <>
          <Button variant="secondary" onClick={onClose}>Cancel</Button>
          <Button disabled={create.isPending} onClick={() => create.mutate()}>Mute</Button>
        </>
      }
    >
      <div className={styles.muteForm}>
        <fieldset className={styles.fieldset}>
          <legend>What to mute</legend>
          {scopes.map(s => (
            <label key={s.id} className={styles.radioLabel}>
              <input type="radio" name="scope" checked={scope === s.id} onChange={() => setScope(s.id)} />
              {s.label}
            </label>
          ))}
        </fieldset>
        <fieldset className={styles.fieldset}>
          <legend>For how long</legend>
          <SegmentedControl
            aria-label="Mute duration"
            value={duration}
            onChange={setDuration}
            options={MUTE_DURATIONS.map(d => ({ value: d.hours, label: d.label }))}
          />
        </fieldset>
        <Input label="Reason (optional)" value={reason} maxLength={500} onChange={e => setReason(e.target.value)} placeholder="e.g. Backup server SSHes into every host" />
        <p className={styles.muted}>Matching open incidents are acknowledged and closed; nothing matching is recorded while the mute lasts.</p>
      </div>
    </Modal>
  );
}
