import { useMemo, useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import { useMutation, useQuery, useQueryClient, keepPreviousData } from '@tanstack/react-query';
import { ResponsiveContainer, BarChart, Bar, XAxis, YAxis, CartesianGrid, Tooltip } from 'recharts';
import {
  mdiShieldAlertOutline, mdiShieldCheckOutline, mdiAlertOctagon, mdiAlert, mdiInformationOutline,
  mdiCheck, mdiCheckAll, mdiBellOffOutline, mdiDelete, mdiRefresh, mdiSwapHorizontal, mdiOpenInNew,
  mdiDownload, mdiPlus, mdiPencil,
} from '@mdi/js';
import {
  api,
  errorMessage,
  type ClientDto,
  type IdsEvidenceDto,
  type IdsIncidentDto,
  type IdsIncidentFilter,
  type IdsMuteDirection,
  type IdsRuleDto,
  type IdsSeverity,
  type IdsSuppressionDto,
  type IdsSuppressionSaveDto,
} from '../api';
import { Card, StatCard, Button, Modal, EmptyState, SkeletonTable, SkeletonStatRow, Tabs, SegmentedControl, SearchInput, IconButton, Input, Pagination, Toggle, Select } from '../components/ui';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { TimeRangeSelector, useTimeRange } from '../components/TimeRangeSelector';
import { DetailPanel } from '../components/DetailPanel';
import { MobileList, MobileListRow, MobileFilters, Facts } from '../components/MobileList';
import { useIsMobile } from '../hooks/useIsMobile';
import { FilterCombobox, type FilterComboboxOption } from '../components/FilterCombobox';
import { ClientIcon, useClientDirectory, clientDisplayName } from '../components/ClientIcon';
import { MdiIcon } from '../components/MdiIcon';
import { useUrlState, useUrlArrayState, useUrlNumberState, useSetUrlState, useDetailSelection } from '../hooks/useUrlState';
import { useAuth } from '../hooks/useAuth';
import { useToast } from '../hooks/useToast';
import { formatBytes, formatDurationBetween, formatRelative } from '../utils';
import styles from './SecurityPage.module.css';

type Tab = 'incidents' | 'mutes' | 'rules' | 'feeds';
type StatusFilter = 'all' | 'open' | 'resolved';

const PAGE_SIZE = 50;

/** New incidents arrive over SignalR; polling only catches resolutions and hit counts. */
const FALLBACK_POLL_MS = 60_000;

const SEVERITY_META: Record<IdsSeverity, { icon: string; label: string; className: string }> = {
  critical: { icon: mdiAlertOctagon, label: 'Critical', className: styles.sevCritical },
  warning: { icon: mdiAlert, label: 'Warning', className: styles.sevWarning },
  info: { icon: mdiInformationOutline, label: 'Info', className: styles.sevInfo },
};

/** Validated against both themes: red/amber/blue stay distinct under deuteranopia when stacked. */
// The same status colours as the severity badges and icons
const SERIES = { critical: 'var(--color-error)', warning: 'var(--color-warning)', info: 'var(--color-info)' };

const MUTE_DURATIONS: { label: string; hours: number | null }[] = [
  { label: '24 hours', hours: 24 },
  { label: '7 days', hours: 24 * 7 },
  { label: '30 days', hours: 24 * 30 },
  { label: 'Until removed', hours: null },
];

function formatDateTime(ts: string): string {
  return new Date(ts).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', second: '2-digit' });
}

function SeverityIcon({ severity, size = 14 }: { severity: IdsSeverity; size?: number }) {
  const meta = SEVERITY_META[severity];
  return (
    <span className={`${styles.sevIcon} ${meta.className}`} title={meta.label} aria-label={meta.label}>
      <MdiIcon path={meta.icon} size={size} />
    </span>
  );
}

function clientText(i: Pick<IdsIncidentDto, 'clientName' | 'clientIp' | 'clientKey'>): string | null {
  return i.clientName ?? i.clientIp ?? i.clientKey;
}

function peerText(i: Pick<IdsIncidentDto, 'peerDomain' | 'peerIp' | 'port'>): string | null {
  const host = i.peerDomain ?? i.peerIp;
  if (!host) return i.port !== null ? `port ${i.port}` : null;
  return i.port !== null ? `${host}:${i.port}` : host;
}

/** Same filter the Connections page builds from a live detection, for jumping back to the flows. */
function connectionsLink(i: IdsIncidentDto): string {
  const params = new URLSearchParams();
  if (i.clientKey) params.set('client', i.clientKey);
  if (i.port !== null) params.set('dstPort', String(i.port));
  if (i.peerIp) params.set('destination', i.peerIp);
  return `/connections?${params.toString()}`;
}

export function SecurityPage() {
  const [hours, setHours] = useTimeRange();
  const [tab, setTab] = useUrlState<Tab>('tab', 'incidents');
  const { role } = useAuth();
  const isAdmin = role === 'admin';

  return (
    <div className={styles.page}>
      <PageHeader title="Security" icon={mdiShieldAlertOutline} subtitle="Intrusion detection — what happened, when">
        {tab === 'incidents' && <TimeRangeSelector value={hours} onChange={setHours} />}
        <RefreshButton queryKeys={['ids']} />
      </PageHeader>

      <Tabs
        value={tab}
        onChange={setTab}
        items={[
          { id: 'incidents', label: 'Incidents' },
          { id: 'mutes', label: 'Mutes' },
          { id: 'rules', label: 'Rules' },
          { id: 'feeds', label: 'Threat intel & sources' },
        ]}
      />

      {tab === 'incidents' && <IncidentsTab hours={hours} isAdmin={isAdmin} />}
      {tab === 'mutes' && <MutesTab isAdmin={isAdmin} />}
      {tab === 'rules' && <RulesTab isAdmin={isAdmin} />}
      {tab === 'feeds' && <FeedsTab isAdmin={isAdmin} />}
    </div>
  );
}

// ── Incidents ──

/** Runs the reverse of an action from its "Undo" toast, then refreshes what it changed. */
function useUndo(): (reverse: () => Promise<unknown>) => void {
  const queryClient = useQueryClient();
  const toast = useToast();
  return (reverse) => {
    reverse()
      .then(() => {
        void queryClient.invalidateQueries({ queryKey: ['ids'] });
        void queryClient.invalidateQueries({ queryKey: ['ids-live'] });
      })
      .catch((e) => toast.error(`Undo failed: ${errorMessage(e)}`));
  };
}

function IncidentsTab({ hours, isAdmin }: { hours: number; isAdmin: boolean }) {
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

  const { data: incidents, isLoading, dataUpdatedAt } = useQuery({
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

  const overview = (
      <div className={styles.overview}>
        <Card title="Incidents Over Time">
          {timeline.length === 0 ? <div className={styles.chartEmpty} /> : (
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
          <TopList
            items={summary?.byRule ?? []}
            active={key => ruleFilter.has(key)}
            onSelect={key => setRuleFilter(ruleFilter.has(key) && ruleFilter.size === 1 ? new Set() : new Set([key]))}
          />
        </Card>
        <Card title="Top Clients">
          <TopList
            items={summary?.byClient ?? []}
            active={key => client === key}
            onSelect={key => setClient(client === key ? null : key)}
          />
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
      <div className={`${styles.stats} stat-strip`}>
        {summaryLoading ? <SkeletonStatRow count={5} /> : (
          <>
            <StatCard label="Open critical" value={<span className={summary?.openCritical ? styles.textCritical : ''}>{summary?.openCritical ?? 0}</span>} />
            <StatCard label="Open warnings" value={<span className={summary?.openWarning ? styles.textWarning : ''}>{summary?.openWarning ?? 0}</span>} />
            <StatCard label="Open info" value={summary?.openInfo ?? 0} />
            <StatCard label="Unacknowledged" value={summary?.unacknowledged ?? 0} />
            <StatCard label="Incidents in range" value={summary?.inRange ?? 0} />
          </>
        )}
      </div>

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
          {isLoading ? <SkeletonTable cols={7} rows={8} /> : (incidents?.items.length ?? 0) === 0 ? (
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
                      subtitle={<Facts items={[clientText(i), peerText(i)]} />}
                      value={formatRelative(i.lastSeenAt)}
                      subValue={`${i.hitCount.toLocaleString()} hit${i.hitCount === 1 ? '' : 's'}`}
                    />
                  ))}
                </MobileList>
              ) : (
              <div className={styles.tableWrap}>
                <table className={styles.table}>
                  <thead>
                    <tr>
                      <th style={{ width: 32 }} />
                      <th>Incident</th>
                      <th>Client</th>
                      <th>Peer</th>
                      <th>First seen</th>
                      <th>Duration</th>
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
                        <td><SeverityIcon severity={i.severity} /></td>
                        <td className={styles.titleCell}>
                          <div className={styles.incTitle}>
                            {i.title}
                            {i.isOpen && <span className={styles.liveBadge}>Active</span>}
                          </div>
                          <div className={styles.incDetail}>{i.detail}</div>
                        </td>
                        <td>{clientText(i) ?? '—'}</td>
                        <td className="mono">{peerText(i) ?? '—'}</td>
                        <td title={i.firstSeenAt}>{formatDateTime(i.firstSeenAt)}</td>
                        <td>{i.isOpen ? `${formatDurationBetween(i.firstSeenAt, new Date(dataUpdatedAt).toISOString())}+` : formatDurationBetween(i.firstSeenAt, i.lastSeenAt)}</td>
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

  const incident = data?.incident;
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
            {isAdmin && (
              <Button size="small" variant="secondary" onClick={() => setMuting(true)}>
                <MdiIcon path={mdiBellOffOutline} size={14} /> Mute…
              </Button>
            )}
          </div>

          <h4 className={styles.sectionLabel}>Evidence</h4>
          <EvidenceTable rows={data!.evidence} />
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

function EvidenceTable({ rows }: { rows: IdsEvidenceDto[] }) {
  // Evidence mixes sources (flows, log lines, DNS queries); only show columns that carry data
  const columns = useMemo(() => EVIDENCE_COLUMNS.filter(c =>
    c.key === 'time' || rows.some(r => c.key === 'bytes' ? r.txBytes !== null || r.rxBytes !== null : r[c.key] !== null)), [rows]);
  const sameTime = rows.length > 1 && rows.every(r => r.time === rows[0].time);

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

type MuteScope = 'rule-client' | 'rule-peer' | 'client' | 'peer' | 'rule';

function MuteDialog({ incident, onClose }: { incident: IdsIncidentDto; onClose: () => void }) {
  const queryClient = useQueryClient();
  const toast = useToast();
  const client = incident.clientKey ?? incident.clientIp;
  const peer = incident.peerDomain ?? incident.peerIp;
  const scopes = ([
    client && { id: 'rule-client', label: `"${incident.ruleTitle}" for ${clientText(incident)}` },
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
        clients: (scope === 'rule-client' || scope === 'client') && client ? [client] : [],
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

// ── Mutes ──

const MUTE_PROTOCOLS = ['TCP', 'UDP', 'ICMP', 'GRE', 'ESP'];
const PORT_SPEC = /^\s*\d{1,5}(\s*-\s*\d{1,5})?(\s*,\s*\d{1,5}(\s*-\s*\d{1,5})?)*\s*,?\s*$/;

function portSpecError(spec: string): string | undefined {
  if (!spec.trim()) return undefined;
  if (!PORT_SPEC.test(spec)) return 'Ports and ranges, e.g. 22, 80, 6000-6100';
  for (const part of spec.split(',').filter(p => p.trim())) {
    const [from, to = from] = part.split('-').map(p => Number(p.trim()));
    if (from > 65535 || to > 65535 || from > to) return `${part.trim()} is not a valid port or range`;
  }
  return undefined;
}

function toSaveDto(s: IdsSuppressionDto): IdsSuppressionSaveDto {
  return {
    name: s.name, enabled: s.enabled, ruleIds: s.ruleIds, clients: s.clients, peer: s.peer, ports: s.ports,
    sourcePorts: s.sourcePorts, protocol: s.protocol, direction: s.direction, maxSeverity: s.maxSeverity, reason: s.reason,
  };
}

function clientLabel(key: string, clientsByKey: Map<string, ClientDto>): string {
  const c = clientsByKey.get(key.toUpperCase());
  return c ? c.displayName ?? c.hostname ?? c.ipAddress ?? c.macAddress : key;
}

function trafficText(s: IdsSuppressionDto): string | null {
  const parts = [
    s.peer,
    s.ports && `dst ${s.ports}`,
    s.sourcePorts && `src ${s.sourcePorts}`,
    s.protocol,
    s.direction,
  ].filter(Boolean);
  return parts.length ? parts.join(' · ') : null;
}

function useMuteClients() {
  const { clients: list } = useClientDirectory();
  return useMemo(() => ({ list, byKey: new Map(list.map(c => [c.macAddress.toUpperCase(), c])) }), [list]);
}

function MutesTab({ isAdmin }: { isAdmin: boolean }) {
  const queryClient = useQueryClient();
  const toast = useToast();
  const undo = useUndo();
  const { data, isLoading, dataUpdatedAt } = useQuery({ queryKey: ['ids', 'suppressions'], queryFn: () => api.getIdsSuppressions() });
  const { data: rules } = useQuery({ queryKey: ['ids', 'rules'], queryFn: () => api.getIdsRules(), staleTime: 60_000 });
  const clients = useMuteClients();
  const [editing, setEditing] = useState<IdsSuppressionDto | 'new' | null>(null);

  const remove = useMutation({
    mutationFn: (s: IdsSuppressionDto) => api.deleteIdsSuppression(s.id),
    onSuccess: (_result, s) => {
      void queryClient.invalidateQueries({ queryKey: ['ids'] });
      // Expiry is set in whole hours, so a restored mute may last up to an hour longer
      const hoursLeft = s.expiresAt === null ? null : Math.ceil((Date.parse(s.expiresAt) - Date.now()) / 3_600_000);
      toast.success('Mute removed', hoursLeft !== null && hoursLeft <= 0 ? undefined : {
        label: 'Undo',
        onClick: () => undo(() => api.createIdsSuppression({ ...toSaveDto(s), durationHours: hoursLeft, acknowledgeOpen: false })),
      });
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const setEnabled = useMutation({
    mutationFn: ({ s, enabled }: { s: IdsSuppressionDto; enabled: boolean }) =>
      api.updateIdsSuppression(s.id, { ...toSaveDto(s), enabled, keepExpiry: true, acknowledgeOpen: false }),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['ids'] });
      void queryClient.invalidateQueries({ queryKey: ['ids-live'] });
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const ruleTitle = (id: string) => rules?.find(r => r.id === id)?.title ?? id;
  const now = dataUpdatedAt;
  return (
    <Card
      title="Mutes"
      actions={isAdmin && (
        <Button size="small" onClick={() => setEditing('new')}>
          <MdiIcon path={mdiPlus} size={14} /> Add mute
        </Button>
      )}
    >
      {isLoading ? <SkeletonTable cols={7} rows={4} /> : (data?.length ?? 0) === 0 ? (
        <EmptyState
          icon={<MdiIcon path={mdiBellOffOutline} size={32} />}
          title="Nothing is muted"
          description="Mute a false positive from its incident panel, or add a mute that matches rules, clients, a peer, ports, protocol or direction."
        />
      ) : (
        <div className={styles.tableWrap}>
          <table className={styles.table}>
            <thead>
              <tr>
                <th style={{ width: 48 }}>On</th>
                <th>Name</th>
                <th>Rules</th>
                <th>Clients</th>
                <th>Traffic</th>
                <th>Severity</th>
                <th>Expires</th>
                {isAdmin && <th style={{ width: 72 }} />}
              </tr>
            </thead>
            <tbody>
              {data!.map(s => {
                const expired = s.expiresAt !== null && new Date(s.expiresAt).getTime() < now;
                const traffic = trafficText(s);
                return (
                  <tr key={s.id} className={`${styles.staticRow} ${expired || !s.enabled ? styles.ackRow : ''}`}>
                    <td>
                      <Toggle
                        checked={s.enabled}
                        disabled={!isAdmin || setEnabled.isPending}
                        aria-label={s.enabled ? 'Disable mute' : 'Enable mute'}
                        onChange={enabled => setEnabled.mutate({ s, enabled })}
                      />
                    </td>
                    <td className={styles.noteCell} title={`Created ${formatDateTime(s.createdAt)}${s.createdBy ? ` by ${s.createdBy}` : ''}`}>
                      {s.name ?? <span className={styles.muted}>Unnamed</span>}
                      {s.reason && <div className={styles.muted} title={s.reason}>{s.reason}</div>}
                    </td>
                    <td className={styles.wrapCell}>{s.ruleIds.length ? s.ruleIds.map(ruleTitle).join(', ') : <span className={styles.muted}>Any rule</span>}</td>
                    <td className={styles.wrapCell}>{s.clients.length ? s.clients.map(c => clientLabel(c, clients.byKey)).join(', ') : <span className={styles.muted}>Any</span>}</td>
                    <td className="mono">{traffic ?? <span className={styles.muted}>Any</span>}</td>
                    <td>{s.maxSeverity ? `Up to ${SEVERITY_META[s.maxSeverity].label.toLowerCase()}` : <span className={styles.muted}>All</span>}</td>
                    <td>{s.expiresAt ? (expired ? 'Expired' : formatDateTime(s.expiresAt)) : 'Never'}</td>
                    {isAdmin && (
                      <td className={styles.rowActions}>
                        <IconButton icon={mdiPencil} label="Edit mute" onClick={() => setEditing(s)} />
                        <IconButton icon={mdiDelete} label="Remove mute" danger disabled={remove.isPending} onClick={() => remove.mutate(s)} />
                      </td>
                    )}
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
      {editing && (
        <MuteEditor
          mute={editing === 'new' ? null : editing}
          rules={rules ?? []}
          clients={clients.list}
          onClose={() => setEditing(null)}
        />
      )}
    </Card>
  );
}

function Field({ label, hint, wide, children }: { label: string; hint?: string; wide?: boolean; children: ReactNode }) {
  return (
    <div className={`${styles.field} ${wide ? styles.fieldWide : ''}`}>
      <span className={styles.fieldLabel}>{label}</span>
      {children}
      {hint && <span className={styles.muted}>{hint}</span>}
    </div>
  );
}

function SelectedChips({ values, label, emptyText, onRemove }: {
  values: Set<string>;
  label: (value: string) => string;
  emptyText: string;
  onRemove: (value: string) => void;
}) {
  return (
    <div className={styles.chipList}>
      {values.size === 0 ? <span className={styles.muted}>{emptyText}</span> : [...values].map(v => (
        <button key={v} type="button" className={styles.chip} onClick={() => onRemove(v)} title="Remove">
          {label(v)} ×
        </button>
      ))}
    </div>
  );
}

function MuteEditor({ mute, rules, clients, onClose }: {
  mute: IdsSuppressionDto | null;
  rules: IdsRuleDto[];
  clients: ClientDto[];
  onClose: () => void;
}) {
  const queryClient = useQueryClient();
  const toast = useToast();
  const [name, setName] = useState(mute?.name ?? '');
  const [enabled, setEnabled] = useState(mute?.enabled ?? true);
  const [ruleIds, setRuleIds] = useState(() => new Set(mute?.ruleIds ?? []));
  const [clientKeys, setClientKeys] = useState(() => new Set(mute?.clients ?? []));
  const [peer, setPeer] = useState(mute?.peer ?? '');
  const [ports, setPorts] = useState(mute?.ports ?? '');
  const [sourcePorts, setSourcePorts] = useState(mute?.sourcePorts ?? '');
  const [protocol, setProtocol] = useState(mute?.protocol ?? '');
  const [direction, setDirection] = useState<IdsMuteDirection | null>(mute?.direction ?? null);
  const [maxSeverity, setMaxSeverity] = useState<IdsSeverity | null>(mute?.maxSeverity ?? null);
  const [reason, setReason] = useState(mute?.reason ?? '');
  const [expiry, setExpiry] = useState<number | null | 'keep'>(mute ? 'keep' : null);
  const [acknowledge, setAcknowledge] = useState(true);

  const ruleOptions = useMemo(() => rules.map(r => ({ value: r.id, label: r.title, sublabel: r.source })), [rules]);
  const clientsByKey = useMemo(() => new Map(clients.map(c => [c.macAddress.toUpperCase(), c])), [clients]);
  const clientOptions = useMemo(() => {
    const options: FilterComboboxOption[] = clients.map(c => ({
      value: c.macAddress.toUpperCase(),
      label: clientDisplayName(c),
      sublabel: [c.ipAddress, c.macAddress].filter(Boolean).join(' · '),
      icon: <ClientIcon client={c} size={14} />,
    }));
    // Keys saved earlier (an IP, a client since removed) stay selectable
    for (const key of mute?.clients ?? [])
      if (!clientsByKey.has(key.toUpperCase())) options.push({ value: key, label: key, sublabel: '' });
    return options;
  }, [clients, clientsByKey, mute]);

  const portsError = portSpecError(ports);
  const sourcePortsError = portSpecError(sourcePorts);
  const hasCriteria = ruleIds.size > 0 || clientKeys.size > 0 || !!peer.trim() || !!ports.trim() || !!sourcePorts.trim()
    || !!protocol || !!direction || !!maxSeverity;

  const save = useMutation({
    mutationFn: () => {
      const dto: IdsSuppressionSaveDto = {
        name: name.trim() || null,
        enabled,
        ruleIds: [...ruleIds],
        clients: [...clientKeys],
        peer: peer.trim() || null,
        ports: ports.trim() || null,
        sourcePorts: sourcePorts.trim() || null,
        protocol: protocol || null,
        direction,
        maxSeverity,
        reason: reason.trim() || null,
        durationHours: expiry === 'keep' ? null : expiry,
        keepExpiry: expiry === 'keep',
        acknowledgeOpen: acknowledge,
      };
      return mute ? api.updateIdsSuppression(mute.id, dto) : api.createIdsSuppression(dto);
    },
    onSuccess: () => {
      toast.success(mute ? 'Mute updated' : 'Mute added');
      void queryClient.invalidateQueries({ queryKey: ['ids'] });
      void queryClient.invalidateQueries({ queryKey: ['ids-live'] });
      onClose();
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const expiryOptions: { value: number | null | 'keep'; label: string }[] = [
    ...(mute ? [{ value: 'keep' as const, label: mute.expiresAt ? `Keep (${formatDateTime(mute.expiresAt)})` : 'Keep (never)' }] : []),
    ...MUTE_DURATIONS.map(d => ({ value: d.hours, label: d.label })),
  ];

  function without(set: Set<string>, value: string): Set<string> {
    const next = new Set(set);
    next.delete(value);
    return next;
  }

  return (
    <Modal
      open
      onClose={onClose}
      title={mute ? 'Edit mute' : 'Add mute'}
      className={styles.muteEditor}
      footer={
        <>
          <Button variant="secondary" onClick={onClose}>Cancel</Button>
          <Button disabled={save.isPending || !hasCriteria || !!portsError || !!sourcePortsError} onClick={() => save.mutate()}>
            {mute ? 'Save' : 'Add mute'}
          </Button>
        </>
      }
    >
      <div className={styles.editorGrid}>
        <Field label="Name">
          <Input value={name} maxLength={100} onChange={e => setName(e.target.value)} placeholder="e.g. Backup server SSH" />
        </Field>
        <Field label="Enabled">
          <Toggle checked={enabled} onChange={setEnabled} aria-label="Enabled" />
        </Field>

        <Field label="Rules">
          <div className={styles.pickerRow}>
            <FilterCombobox label="Rules" options={ruleOptions} selected={ruleIds} onChange={setRuleIds} />
            <SelectedChips
              values={ruleIds}
              label={id => rules.find(r => r.id === id)?.title ?? id}
              emptyText="Any rule"
              onRemove={id => setRuleIds(without(ruleIds, id))}
            />
          </div>
        </Field>

        <Field label="Clients">
          <div className={styles.pickerRow}>
            <FilterCombobox label="Clients" options={clientOptions} selected={clientKeys} onChange={setClientKeys} />
            <SelectedChips
              values={clientKeys}
              label={key => clientLabel(key, clientsByKey)}
              emptyText="Any client"
              onRemove={key => setClientKeys(without(clientKeys, key))}
            />
          </div>
        </Field>

        <Field label="Peer" hint="IP address or hostname; a hostname also covers its subdomains" wide>
          <Input value={peer} maxLength={255} onChange={e => setPeer(e.target.value)} placeholder="Any" />
        </Field>

        <Field label="Destination port">
          <Input value={ports} onChange={e => setPorts(e.target.value)} placeholder="Any, e.g. 22, 6000-6100" error={portsError} />
        </Field>
        <Field label="Source port" hint={sourcePortsError ? undefined : 'Flows spanning many source ports still match'}>
          <Input value={sourcePorts} onChange={e => setSourcePorts(e.target.value)} placeholder="Any" error={sourcePortsError} />
        </Field>

        <Field label="Protocol">
          <Select value={protocol} onChange={e => setProtocol(e.target.value)} aria-label="Protocol">
            <option value="">Any</option>
            {MUTE_PROTOCOLS.map(p => <option key={p} value={p}>{p}</option>)}
          </Select>
        </Field>
        <Field label="Direction">
          <SegmentedControl
            aria-label="Direction"
            value={direction}
            onChange={setDirection}
            options={[{ value: null, label: 'Both' }, { value: 'outbound', label: 'Outbound' }, { value: 'inbound', label: 'Inbound' }]}
          />
        </Field>

        <Field label="Severity muted" hint="Worse findings still raise incidents" wide>
          <SegmentedControl
            aria-label="Severity muted"
            value={maxSeverity}
            onChange={setMaxSeverity}
            options={[{ value: null, label: 'All' }, { value: 'warning', label: 'Up to warning' }, { value: 'info', label: 'Info only' }]}
          />
        </Field>

        <Field label="Expires" wide>
          <SegmentedControl aria-label="Expires" value={expiry} onChange={setExpiry} options={expiryOptions} />
        </Field>

        <Field label="Notes" wide>
          <Input value={reason} maxLength={500} onChange={e => setReason(e.target.value)} placeholder="Why this is muted" />
        </Field>

        <label className={`${styles.checkLabel} ${styles.fieldWide}`}>
          <input type="checkbox" checked={acknowledge} onChange={e => setAcknowledge(e.target.checked)} />
          Acknowledge and close matching open incidents
        </label>
        {!hasCriteria && <p className={`${styles.muted} ${styles.fieldWide}`}>Set at least one rule, client, peer, port, protocol, direction or severity.</p>}
      </div>
    </Modal>
  );
}

// ── Rules ──

function RulesTab({ isAdmin }: { isAdmin: boolean }) {
  const queryClient = useQueryClient();
  const toast = useToast();
  const { data: rules, isLoading } = useQuery({ queryKey: ['ids', 'rules'], queryFn: () => api.getIdsRules() });
  const { data: status } = useQuery({ queryKey: ['ids', 'rules', 'status'], queryFn: () => api.getIdsRuleStatus(), refetchInterval: 30_000 });

  const reload = useMutation({
    mutationFn: () => api.reloadIdsRules(),
    onSuccess: (next) => {
      void queryClient.invalidateQueries({ queryKey: ['ids', 'rules'] });
      if (next.error) toast.error('Rules file rejected — previous rules stay active');
      else toast.success(next.exists ? 'Rules reloaded' : 'No override file — using the built-in rules');
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const download = useMutation({
    mutationFn: () => api.downloadEffectiveIdsRules(),
    onError: (e) => toast.error(errorMessage(e)),
  });

  return (
    <>
      <Card
        title="Rules file"
        actions={
          <>
            <Button size="small" variant="secondary" disabled={download.isPending} onClick={() => download.mutate()}>
              <MdiIcon path={mdiDownload} size={14} /> Effective rules
            </Button>
            {isAdmin && (
              <Button size="small" variant="secondary" disabled={reload.isPending} onClick={() => reload.mutate()}>
                <MdiIcon path={mdiRefresh} size={14} /> Reload
              </Button>
            )}
          </>
        }
      >
        <p className={styles.muted}>
          Rules, thresholds and lists come from the built-in <span className="mono">ids-rules.json</span>.
          {status?.path
            ? <> Overrides in <span className="mono">{status.path}</span> are merged on top and picked up within seconds of saving.</>
            : <> Set <span className="mono">Ids__RulesFile</span> to a file path to override them.</>}
          {' '}An override patches a rule by id, e.g. <span className="mono">{'{"rules": [{"id": "dns-bypass", "exclude": [{"client": ["dc01"]}]}]}'}</span>.
          Download the effective rules for the full format and every field.
        </p>
        {status && (
          <p className={styles.muted}>
            {status.path == null ? 'No override file configured.'
              : !status.exists ? 'Override file not present — built-in rules active.'
              : `Override loaded ${formatDateTime(status.loadedAt)}, customising ${status.customizedRules.length} rule${status.customizedRules.length === 1 ? '' : 's'}.`}
          </p>
        )}
        {status?.error && (
          <div className={styles.rulesError} role="alert">
            <strong>Override file rejected, previous rules stay active.</strong>
            <span className="mono">{status.error}</span>
          </div>
        )}
      </Card>

      <Card title="Rules">
        {isLoading ? <SkeletonTable cols={4} rows={8} /> : (
          <div className={styles.tableWrap}>
            <table className={styles.table}>
              <thead>
                <tr>
                  <th>Rule</th>
                  <th>Source</th>
                  <th>Severity</th>
                  <th>State</th>
                </tr>
              </thead>
              <tbody>
                {rules?.map(r => (
                  <tr key={r.id} className={`${styles.staticRow} ${r.enabled ? '' : styles.ruleDisabled}`}>
                    <td className={styles.titleCell}>
                      <div className={styles.incTitle}>
                        {r.title} <span className={`mono ${styles.ruleId}`}>{r.id}</span>
                      </div>
                      <div className={styles.incDetail}>{r.description}</div>
                    </td>
                    <td>{r.source}</td>
                    <td><SeverityIcon severity={r.defaultSeverity} /></td>
                    <td>
                      <div className={styles.ruleTags}>
                        <span className={styles.ruleTag}>{r.enabled ? 'Enabled' : 'Disabled'}</span>
                        {r.customized && <span className={styles.ruleTag}>Customised</span>}
                        {r.muted && <span className={styles.ruleTag}>Muted</span>}
                      </div>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>
    </>
  );
}

// ── Threat intel & sources ──

function FeedsTab({ isAdmin }: { isAdmin: boolean }) {
  const queryClient = useQueryClient();
  const toast = useToast();
  const { data: feeds, isLoading } = useQuery({ queryKey: ['ids', 'feeds'], queryFn: () => api.getIdsFeeds(), refetchInterval: 30_000 });
  const { data: settings } = useQuery({ queryKey: ['ids', 'settings'], queryFn: () => api.getIdsSettings() });
  const [patternsDraft, setPatternsDraft] = useState<string | null>(null);
  const [authKeyDraft, setAuthKeyDraft] = useState('');

  const saveAuthKey = useMutation({
    mutationFn: (key: string) => api.setAbuseChAuthKey(key),
    onSuccess: (next, key) => {
      queryClient.setQueryData(['ids', 'feeds'], next);
      setAuthKeyDraft('');
      toast.success(key ? 'Auth-Key saved — downloading URLhaus and ThreatFox' : 'Auth-Key removed');
    },
    onError: (e) => toast.error(errorMessage(e)),
  });
  const needsAuthKey = feeds?.some(f => f.requiresAuthKey) ?? false;
  const hasAuthKey = feeds?.some(f => f.hasAuthKey) ?? false;

  const toggle = useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) => api.setIdsFeedEnabled(id, enabled),
    onSuccess: (next) => queryClient.setQueryData(['ids', 'feeds'], next),
    onError: (e) => toast.error(errorMessage(e)),
  });

  const refresh = useMutation({
    mutationFn: () => api.refreshIdsFeeds(),
    onSuccess: () => toast.info('Downloading feeds in the background'),
    onError: (e) => toast.error(errorMessage(e)),
  });

  const savePatterns = useMutation({
    mutationFn: (patterns: string[]) => api.updateIdsSettings({ addressListPatterns: patterns }),
    onSuccess: (next) => {
      queryClient.setQueryData(['ids', 'settings'], next);
      setPatternsDraft(null);
      toast.success('Saved');
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const patternsValue = patternsDraft ?? settings?.addressListPatterns.join(', ') ?? '';

  return (
    <>
      <Card
        title="Threat-intel feeds"
        actions={isAdmin && (
          <Button size="small" variant="secondary" disabled={refresh.isPending} onClick={() => refresh.mutate()}>
            <MdiIcon path={mdiRefresh} size={14} /> Refresh now
          </Button>
        )}
      >
        {isLoading ? <SkeletonTable cols={5} rows={6} /> : (
          <div className={styles.tableWrap}>
            <table className={styles.table}>
              <thead>
                <tr>
                  <th>Feed</th>
                  <th>Type</th>
                  <th>Severity</th>
                  <th className={styles.right}>Entries</th>
                  <th>Updated</th>
                  <th>Enabled</th>
                </tr>
              </thead>
              <tbody>
                {feeds?.map(f => (
                  <tr key={f.id} className={styles.staticRow}>
                    <td className={styles.titleCell}>
                      <div className={styles.incTitle}>
                        {f.name}
                        <a href={f.infoUrl} target="_blank" rel="noopener noreferrer" className={styles.extLink} aria-label={`${f.name} website`}>
                          <MdiIcon path={mdiOpenInNew} size={12} />
                        </a>
                      </div>
                      <div className={styles.incDetail}>{f.description}</div>
                      {f.error && <div className={styles.feedError}>{f.error}</div>}
                    </td>
                    <td>{f.kind === 'Ip' ? 'IP / CIDR' : 'Domain'}</td>
                    <td><SeverityIcon severity={f.severity} /></td>
                    <td className={styles.right}>{f.enabled ? f.entries.toLocaleString() : '—'}</td>
                    <td>{f.updatedAt ? formatDateTime(f.updatedAt) : f.enabled ? 'Pending' : '—'}</td>
                    <td>
                      <Toggle
                        checked={f.enabled}
                        disabled={!isAdmin || toggle.isPending}
                        onChange={(enabled) => toggle.mutate({ id: f.id, enabled })}
                        aria-label={f.enabled ? `Disable ${f.name}` : `Enable ${f.name}`}
                      />
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        {needsAuthKey && (
          <div className={styles.authKeyBox}>
            <p className={styles.muted}>
              <strong>abuse.ch Auth-Key</strong> — URLhaus and ThreatFox only download with a free key from{' '}
              <a href="https://auth.abuse.ch/" target="_blank" rel="noopener noreferrer">auth.abuse.ch</a>.
              It is stored encrypted and never shown again.{' '}
              {hasAuthKey ? <span className={styles.authKeySet}>A key is set.</span> : 'No key set.'}
            </p>
            {isAdmin && (
              <div className={styles.patternRow}>
                <input
                  className={styles.textInput}
                  type="password"
                  autoComplete="off"
                  value={authKeyDraft}
                  placeholder={hasAuthKey ? 'Enter a new key to replace it' : 'Paste your Auth-Key'}
                  onChange={e => setAuthKeyDraft(e.target.value)}
                  aria-label="abuse.ch Auth-Key"
                />
                <Button size="small" disabled={!authKeyDraft.trim() || saveAuthKey.isPending} onClick={() => saveAuthKey.mutate(authKeyDraft.trim())}>
                  Save
                </Button>
                {hasAuthKey && (
                  <Button size="small" variant="secondary" disabled={saveAuthKey.isPending} onClick={() => saveAuthKey.mutate('')}>
                    Remove
                  </Button>
                )}
              </div>
            )}
          </div>
        )}
      </Card>

      <Card title="Router Address Lists">
        <p className={styles.muted}>
          Dynamic address-list entries added by your own firewall rules (port-scan detection, brute-force stages) are read every minute.
          A LAN host on a watched list becomes a warning; internet hosts are rolled up per list. Wildcards: <span className="mono">*</span>.
        </p>
        <div className={styles.patternRow}>
          <input
            className={styles.textInput}
            value={patternsValue}
            disabled={!isAdmin}
            onChange={e => setPatternsDraft(e.target.value)}
            aria-label="Watched address-list patterns"
          />
          {isAdmin && (
            <Button
              size="small"
              disabled={patternsDraft === null || savePatterns.isPending}
              onClick={() => savePatterns.mutate(patternsValue.split(',').map(p => p.trim()).filter(Boolean))}
            >
              Save
            </Button>
          )}
        </div>
      </Card>

      <Card title="What Feeds the IDS">
        <ul className={styles.sourceList}>
          <li><strong>Connection table</strong> — every poll, the router's full conntrack table: scans, sweeps, threat-intel and Tor peers, risky services, DNS bypass, lateral movement, mining pools, SMTP, bulk uploads.</li>
          <li><strong>DNS log</strong> — blocklisted domains, tunnelling, DGA-style lookups and Cloudflare high-risk categories. Needs <span className="mono">/system logging add topics=dns action=remote</span> pointed at MikroNet.</li>
          <li><strong>Router log</strong> — login failures and brute force, logins from the internet, configuration changes, and every firewall rule with <span className="mono">log=yes</span> (the log prefix becomes the incident name).</li>
          <li><strong>ARP table</strong> — an IP moving to another MAC while the old one is still present, and one MAC answering for many IPs.</li>
        </ul>
        <p className={styles.muted}>
          Dropped inbound packets never reach the connection table. To see them, add <span className="mono">log=yes log-prefix=WAN-DROP</span> to your input drop rule,
          or a port-scan rule such as <span className="mono">/ip firewall filter add chain=input protocol=tcp psd=21,3s,3,1 action=add-src-to-address-list address-list=port_scanners</span>.
        </p>
      </Card>
    </>
  );
}
