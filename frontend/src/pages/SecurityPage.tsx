import { useMemo, useState } from 'react';
import { Link } from 'react-router';
import { useMutation, useQuery, useQueryClient, keepPreviousData } from '@tanstack/react-query';
import { ResponsiveContainer, BarChart, Bar, XAxis, YAxis, CartesianGrid, Tooltip } from 'recharts';
import {
  mdiShieldAlertOutline, mdiShieldCheckOutline, mdiAlertOctagon, mdiAlert, mdiInformationOutline,
  mdiCheck, mdiCheckAll, mdiBellOffOutline, mdiDelete, mdiRefresh, mdiSwapHorizontal, mdiOpenInNew,
  mdiChevronLeft, mdiChevronRight, mdiDownload,
} from '@mdi/js';
import {
  api,
  type IdsEvidenceDto,
  type IdsIncidentDto,
  type IdsIncidentFilter,
  type IdsRuleDto,
  type IdsSeverity,
  type IdsSuppressionCreateDto,
} from '../api';
import { Card, StatCard, Button, Modal, EmptyState, SkeletonTable, SkeletonStatRow } from '../components/ui';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { TimeRangeSelector, useTimeRange } from '../components/TimeRangeSelector';
import { DetailPanel } from '../components/DetailPanel';
import { FilterCombobox } from '../components/FilterCombobox';
import { MdiIcon } from '../components/MdiIcon';
import { useUrlState, useUrlArrayState, useUrlNumberState, useSetUrlState } from '../hooks/useUrlState';
import { useAuth } from '../hooks/useAuth';
import { useToast } from '../components/Toast';
import { formatBytes } from '../utils';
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
const SERIES = { critical: '#f03d3d', warning: '#f5a623', info: '#3b82f6' };

const MUTE_DURATIONS: { label: string; hours: number | null }[] = [
  { label: '24 hours', hours: 24 },
  { label: '7 days', hours: 24 * 7 },
  { label: '30 days', hours: 24 * 30 },
  { label: 'Until removed', hours: null },
];

function formatDateTime(ts: string): string {
  return new Date(ts).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', second: '2-digit' });
}

function formatDuration(fromIso: string, toIso: string): string {
  const s = Math.max(0, (new Date(toIso).getTime() - new Date(fromIso).getTime()) / 1000);
  if (s < 60) return `${Math.round(s)}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h ${Math.floor((s % 3600) / 60)}m`;
  return `${Math.floor(s / 86400)}d ${Math.floor((s % 86400) / 3600)}h`;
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

      <div className={styles.tabs} role="tablist">
        {([['incidents', 'Incidents'], ['mutes', 'Mutes'], ['rules', 'Rules'], ['feeds', 'Threat intel & sources']] as const).map(([id, label]) => (
          <button
            key={id}
            role="tab"
            aria-selected={tab === id}
            className={`${styles.tab} ${tab === id ? styles.tabActive : ''}`}
            onClick={() => setTab(id)}
          >
            {label}
          </button>
        ))}
      </div>

      {tab === 'incidents' && <IncidentsTab hours={hours} isAdmin={isAdmin} />}
      {tab === 'mutes' && <MutesTab isAdmin={isAdmin} />}
      {tab === 'rules' && <RulesTab isAdmin={isAdmin} />}
      {tab === 'feeds' && <FeedsTab isAdmin={isAdmin} />}
    </div>
  );
}

// ── Incidents ──

function IncidentsTab({ hours, isAdmin }: { hours: number; isAdmin: boolean }) {
  const [severity, setSeverity] = useUrlState<IdsSeverity>('severity');
  const [status, setStatus] = useUrlState<StatusFilter>('status', 'all');
  const [ruleFilter, setRuleFilter] = useUrlArrayState('rule');
  const [client, setClient] = useUrlState('client');
  const [search, setSearch] = useUrlState('q');
  const [unackOnly, setUnackOnly] = useUrlState('unack');
  const [selectedId, setSelectedId] = useUrlNumberState('incident');
  const setUrlState = useSetUrlState();
  const [page, setPage] = useState(1);
  const [expanded, setExpanded] = useState(false);
  const [searchDraft, setSearchDraft] = useState(search ?? '');
  const queryClient = useQueryClient();
  const toast = useToast();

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
    onSuccess: (n) => {
      toast.success(`Acknowledged ${n} incident${n === 1 ? '' : 's'}`);
      void queryClient.invalidateQueries({ queryKey: ['ids'] });
    },
    onError: (e) => toast.error(String(e)),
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

  return (
    <>
      <div className={styles.stats}>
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

      <div className={styles.overview}>
        <Card title="Incidents over time">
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
        <Card title="Top rules">
          <TopList
            items={summary?.byRule ?? []}
            active={key => ruleFilter.has(key)}
            onSelect={key => setRuleFilter(ruleFilter.has(key) && ruleFilter.size === 1 ? new Set() : new Set([key]))}
          />
        </Card>
        <Card title="Top clients">
          <TopList
            items={summary?.byClient ?? []}
            active={key => client === key}
            onSelect={key => setClient(client === key ? null : key)}
          />
        </Card>
      </div>

      <div className={styles.filterBar}>
        <div className={styles.segmented} role="group" aria-label="Severity">
          {([[null, 'All'], ['warning', 'Warning+'], ['critical', 'Critical']] as const).map(([value, label]) => (
            <button key={label} className={severity === value ? styles.segActive : ''} onClick={() => setSeverity(value)}>{label}</button>
          ))}
        </div>
        <div className={styles.segmented} role="group" aria-label="Status">
          {([['all', 'All'], ['open', 'Open'], ['resolved', 'Resolved']] as const).map(([value, label]) => (
            <button key={value} className={(status ?? 'all') === value ? styles.segActive : ''} onClick={() => setStatus(value)}>{label}</button>
          ))}
        </div>
        <FilterCombobox label="Rules" options={ruleOptions} selected={ruleFilter} onChange={setRuleFilter} />
        <form
          className={styles.searchForm}
          onSubmit={e => { e.preventDefault(); setSearch(searchDraft.trim() || null); }}
        >
          <input
            className={styles.searchInput}
            placeholder="Search title, IP, domain…"
            value={searchDraft}
            onChange={e => setSearchDraft(e.target.value)}
            onBlur={() => setSearch(searchDraft.trim() || null)}
          />
        </form>
        <label className={styles.checkLabel}>
          <input type="checkbox" checked={!!unackOnly} onChange={e => setUnackOnly(e.target.checked ? '1' : null)} />
          Unacknowledged
        </label>
        {client && (
          <button className={styles.chip} onClick={() => setClient(null)} title="Remove client filter">
            Client: <span className="mono">{client}</span> ×
          </button>
        )}
        {hasFilters && <button className={styles.linkBtn} onClick={clearFilters}>Clear filters</button>}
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
                        <td>{i.isOpen ? `${formatDuration(i.firstSeenAt, new Date(dataUpdatedAt).toISOString())}+` : formatDuration(i.firstSeenAt, i.lastSeenAt)}</td>
                        <td className={styles.right}>{i.hitCount.toLocaleString()}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
              {totalPages > 1 && (
                <div className={styles.pager}>
                  <button className={styles.iconBtn} disabled={page <= 1} onClick={() => setPage(p => p - 1)} aria-label="Previous page">
                    <MdiIcon path={mdiChevronLeft} size={16} />
                  </button>
                  <span>Page {page} of {totalPages} · {incidents!.total.toLocaleString()} incidents</span>
                  <button className={styles.iconBtn} disabled={page >= totalPages} onClick={() => setPage(p => p + 1)} aria-label="Next page">
                    <MdiIcon path={mdiChevronRight} size={16} />
                  </button>
                </div>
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
  const [muting, setMuting] = useState(false);

  const { data, isLoading, error } = useQuery({
    queryKey: ['ids', 'incident', id],
    queryFn: () => api.getIdsIncident(id),
    refetchInterval: 15_000,
  });

  const ack = useMutation({
    mutationFn: () => api.acknowledgeIdsIncident(id),
    onSuccess: () => void queryClient.invalidateQueries({ queryKey: ['ids'] }),
    onError: (e) => toast.error(String(e)),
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
            <dd>{formatDateTime(incident.lastSeenAt)} <span className={styles.muted}>({formatDuration(incident.firstSeenAt, incident.lastSeenAt)})</span></dd>
            <dt>Observed</dt>
            <dd>{incident.hitCount.toLocaleString()}×{incident.peakMetric !== null && <span className={styles.muted}> · peak {incident.peakMetric.toLocaleString(undefined, { maximumFractionDigits: 1 })}</span>}</dd>
            {clientText(incident) && (
              <>
                <dt>Client</dt>
                <dd>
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
      const dto: IdsSuppressionCreateDto = {
        ruleId: scope.startsWith('rule') ? incident.ruleId : null,
        client: scope === 'rule-client' || scope === 'client' ? client : null,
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
    onError: (e) => toast.error(String(e)),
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
          <div className={styles.segmented}>
            {MUTE_DURATIONS.map(d => (
              <button type="button" key={d.label} className={duration === d.hours ? styles.segActive : ''} onClick={() => setDuration(d.hours)}>{d.label}</button>
            ))}
          </div>
        </fieldset>
        <label className={styles.fieldLabel}>
          Reason (optional)
          <input className={styles.textInput} value={reason} maxLength={500} onChange={e => setReason(e.target.value)} placeholder="e.g. Backup server SSHes into every host" />
        </label>
        <p className={styles.muted}>Matching open incidents are acknowledged and closed; nothing matching is recorded while the mute lasts.</p>
      </div>
    </Modal>
  );
}

// ── Mutes ──

function MutesTab({ isAdmin }: { isAdmin: boolean }) {
  const queryClient = useQueryClient();
  const toast = useToast();
  const { data, isLoading, dataUpdatedAt } = useQuery({ queryKey: ['ids', 'suppressions'], queryFn: () => api.getIdsSuppressions() });
  const { data: rules } = useQuery({ queryKey: ['ids', 'rules'], queryFn: () => api.getIdsRules(), staleTime: 60_000 });

  const remove = useMutation({
    mutationFn: (id: string) => api.deleteIdsSuppression(id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['ids'] });
      toast.success('Mute removed');
    },
    onError: (e) => toast.error(String(e)),
  });

  const now = dataUpdatedAt;
  return (
    <Card title="Mutes">
      {isLoading ? <SkeletonTable cols={6} rows={4} /> : (data?.length ?? 0) === 0 ? (
        <EmptyState
          icon={<MdiIcon path={mdiBellOffOutline} size={32} />}
          title="Nothing is muted"
          description="Mute a false positive from its incident panel. Mutes can cover a rule, a client, a peer or a combination."
        />
      ) : (
        <div className={styles.tableWrap}>
          <table className={styles.table}>
            <thead>
              <tr>
                <th>Rule</th>
                <th>Client</th>
                <th>Peer</th>
                <th>Reason</th>
                <th>Created</th>
                <th>Expires</th>
                {isAdmin && <th style={{ width: 40 }} />}
              </tr>
            </thead>
            <tbody>
              {data!.map(s => {
                const expired = s.expiresAt !== null && new Date(s.expiresAt).getTime() < now;
                return (
                  <tr key={s.id} className={expired ? styles.ackRow : ''}>
                    <td>{s.ruleId ? rules?.find(r => r.id === s.ruleId)?.title ?? s.ruleId : <span className={styles.muted}>Any rule</span>}</td>
                    <td className="mono">{s.client ?? <span className={styles.muted}>Any</span>}</td>
                    <td className="mono">{s.peer ?? (s.port !== null ? `port ${s.port}` : <span className={styles.muted}>Any</span>)}</td>
                    <td className={styles.noteCell} title={s.reason ?? undefined}>{s.reason ?? '—'}</td>
                    <td>{formatDateTime(s.createdAt)}{s.createdBy && <span className={styles.muted}> by {s.createdBy}</span>}</td>
                    <td>{s.expiresAt ? (expired ? 'Expired' : formatDateTime(s.expiresAt)) : 'Never'}</td>
                    {isAdmin && (
                      <td>
                        <button className={styles.iconBtn} title="Remove mute" disabled={remove.isPending} onClick={() => remove.mutate(s.id)}>
                          <MdiIcon path={mdiDelete} size={16} />
                        </button>
                      </td>
                    )}
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
    </Card>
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
    onError: (e) => toast.error(String(e)),
  });

  const download = useMutation({
    mutationFn: () => api.downloadEffectiveIdsRules(),
    onError: (e) => toast.error(String(e)),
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

  const toggle = useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) => api.setIdsFeedEnabled(id, enabled),
    onSuccess: (next) => queryClient.setQueryData(['ids', 'feeds'], next),
    onError: (e) => toast.error(String(e)),
  });

  const refresh = useMutation({
    mutationFn: () => api.refreshIdsFeeds(),
    onSuccess: () => toast.info('Downloading feeds in the background'),
    onError: (e) => toast.error(String(e)),
  });

  const savePatterns = useMutation({
    mutationFn: (patterns: string[]) => api.updateIdsSettings({ addressListPatterns: patterns }),
    onSuccess: (next) => {
      queryClient.setQueryData(['ids', 'settings'], next);
      setPatternsDraft(null);
      toast.success('Saved');
    },
    onError: (e) => toast.error(String(e)),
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
                      <button
                        className={`${styles.toggle} ${f.enabled ? styles.toggleOn : ''}`}
                        disabled={!isAdmin || toggle.isPending}
                        onClick={() => toggle.mutate({ id: f.id, enabled: !f.enabled })}
                        aria-label={f.enabled ? `Disable ${f.name}` : `Enable ${f.name}`}
                      />
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>

      <Card title="Router address lists">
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

      <Card title="What feeds the IDS">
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
