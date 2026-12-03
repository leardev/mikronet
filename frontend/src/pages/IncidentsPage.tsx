import { useState } from 'react';
import { Link } from 'react-router';
import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { mdiAccountOffOutline, mdiAlert, mdiAlertOctagon, mdiBellAlertOutline, mdiCheck, mdiCheckCircleOutline, mdiWrenchClock } from '@mdi/js';
import { api, errorMessage, type Incident, type IncidentStatus } from '../api';
import { ConfigChangeList } from '../components/ConfigChanges';
import { DetailPanel } from '../components/DetailPanel';
import { TAB_OF_AREA, formatDateTime } from '../components/device/deviceInsights';
import { useIsAdmin, useTick } from '../components/device/shared';
import { MdiIcon } from '../components/MdiIcon';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { TimeRangeSelector, useTimeRange } from '../components/TimeRangeSelector';
import { Button, Card, EmptyState, SegmentedControl, SkeletonTable, StatusBadge } from '../components/ui';
import { useToast } from '../hooks/useToast';
import { useDetailSelection, useUrlNumberState, useUrlState } from '../hooks/useUrlState';
import { formatDurationBetween } from '../utils';
import styles from './IncidentsPage.module.css';

const TYPE_LABEL: Record<Incident['type'], string> = {
  'device-down': 'Device',
  'device-issue': 'Device issue',
  latency: 'Latency',
  watchdog: 'Watchdog',
  internet: 'Internet',
  security: 'Security',
};

const STATUSES: { value: IncidentStatus; label: string }[] = [
  { value: 'open', label: 'Open' },
  { value: 'resolved', label: 'Resolved' },
  { value: 'all', label: 'All' },
];

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`;

/** Where to look at what the incident is about. */
function subjectLink(i: Incident): { to: string; label: string } | null {
  if (i.source === 'security') return { to: `/security?incident=${i.id}`, label: 'Open in Security' };
  if (i.deviceId) return { to: `/devices/${i.deviceId}${i.area ? `?tab=${TAB_OF_AREA[i.area]}` : ''}`, label: `Open ${i.deviceName ?? 'device'}` };
  if (i.type === 'watchdog') return { to: '/watchdog', label: 'Open Watchdog' };
  return { to: '/', label: 'Show latency' };
}

function SeverityIcon({ incident: i }: { incident: Incident }) {
  const label = `${i.resolvedAt ? 'Resolved, ' : ''}${i.severity}`;
  return (
    <span className={i.resolvedAt ? styles.resolved : i.severity === 'critical' ? styles.critical : styles.warning} title={label}>
      <MdiIcon path={i.resolvedAt ? mdiCheckCircleOutline : i.severity === 'critical' ? mdiAlertOctagon : mdiAlert} size={18} />
      <span className="sr-only">{label}</span>
    </span>
  );
}

/** Every problem of the network in one list; effects are folded into their cause. */
export function IncidentsPage() {
  const [hours, setHours] = useTimeRange();
  const [statusParam, setStatus] = useUrlState<IncidentStatus>('status', 'open');
  const status = statusParam ?? 'open';
  const [selectedId] = useUrlNumberState('incident');
  const detail = useDetailSelection();
  const [expanded, setExpanded] = useState(false);
  const now = useTick(30_000);

  const { data, isLoading, error, refetch } = useQuery({
    queryKey: ['incidents', 'list', status, hours],
    queryFn: () => api.getIncidents(status, hours),
    refetchInterval: 30_000,
    placeholderData: keepPreviousData,
  });

  return (
    <div className={styles.page}>
      <PageHeader title="Incidents" icon={mdiBellAlertOutline} subtitle="Every problem in one place, grouped by cause">
        {status !== 'open' && <TimeRangeSelector value={hours} onChange={setHours} />}
        <RefreshButton queryKeys={['incidents']} />
      </PageHeader>

      <SegmentedControl aria-label="Status" options={STATUSES} value={status} onChange={setStatus} />

      <div className={`${styles.split} ${selectedId !== null ? (expanded ? styles.splitExpanded : styles.splitOpen) : ''}`}>
        <Card>
          {isLoading ? <SkeletonTable cols={4} rows={6} /> : error && !data ? (
            <EmptyState icon={<MdiIcon path={mdiBellAlertOutline} size={32} />} title="Couldn't load incidents" description={error.message}>
              <Button size="small" variant="secondary" onClick={() => refetch()}>Try again</Button>
            </EmptyState>
          ) : !data?.items.length ? (
            <EmptyState
              icon={<MdiIcon path={mdiCheckCircleOutline} size={32} />}
              title={status === 'open' ? 'No open incidents' : 'No incidents in this time range'}
              description="Outages, device issues, failing checks and security findings appear here."
            />
          ) : (
            <ul className={styles.list} aria-label="Incidents">
              {data.items.map(i => (
                <li key={`${i.source}-${i.id}`}>
                  <IncidentRow
                    incident={i}
                    now={now}
                    selected={i.source === 'operations' && i.id === selectedId}
                    onOpen={id => detail.open({ incident: String(id) })}
                  />
                </li>
              ))}
            </ul>
          )}
          {data?.truncated && <p className={styles.muted}>Only the newest incidents are shown. Choose a shorter time range to see the rest.</p>}
        </Card>

        {selectedId !== null && (
          <IncidentPanel
            key={selectedId}
            id={selectedId}
            now={now}
            expanded={expanded}
            onToggleExpand={() => setExpanded(e => !e)}
            onOpen={id => detail.open({ incident: String(id) })}
            onClose={() => detail.close({ incident: null })}
          />
        )}
      </div>
    </div>
  );
}

function durationOf(i: Incident, now: number): string {
  return formatDurationBetween(i.startedAt, i.resolvedAt ?? new Date(Math.max(now, Date.parse(i.startedAt))).toISOString());
}

function IncidentRow({ incident: i, now, selected, onOpen }: { incident: Incident; now: number; selected: boolean; onOpen: (id: number) => void }) {
  const body = (
    <>
      <SeverityIcon incident={i} />
      <span className={styles.main}>
        <span className={styles.title}>{i.title}</span>
        <span className={styles.meta}>
          <span>{TYPE_LABEL[i.type]}</span>
          {i.children.length > 0 && <span>caused {plural(i.children.length, 'other incident')}</span>}
          {i.affectedClients > 0 && <span>{plural(i.affectedClients, 'client')} disconnected</span>}
          {i.occurrences > 1 && <span>{i.occurrences}× in a row</span>}
          {i.acknowledgedAt && <span>acknowledged{i.acknowledgedBy && ` by ${i.acknowledgedBy}`}</span>}
        </span>
      </span>
      {i.inMaintenance && <StatusBadge status="Maintenance" variant="muted" icon={mdiWrenchClock} iconOnly title="Started during maintenance" />}
      <span className={styles.time}>
        <span>{formatDateTime(i.startedAt)}</span>
        <span className={styles.muted}>{i.resolvedAt ? `lasted ${durationOf(i, now)}` : `for ${durationOf(i, now)}`}</span>
      </span>
    </>
  );
  const className = `${styles.row} ${selected ? styles.selected : ''} ${i.acknowledgedAt && !i.resolvedAt ? styles.acknowledged : ''}`;
  // Security incidents have their own detail view with evidence and mutes
  return i.source === 'security'
    ? <Link className={className} to={`/security?incident=${i.id}`}>{body}</Link>
    : <button type="button" className={className} onClick={() => onOpen(i.id)}>{body}</button>;
}

function IncidentPanel({ id, now, expanded, onToggleExpand, onOpen, onClose }: {
  id: number;
  now: number;
  expanded: boolean;
  onToggleExpand: () => void;
  onOpen: (id: number) => void;
  onClose: () => void;
}) {
  const isAdmin = useIsAdmin();
  const toast = useToast();
  const queryClient = useQueryClient();
  const { data, isLoading } = useQuery({ queryKey: ['incidents', 'detail', id], queryFn: () => api.getIncident(id), refetchInterval: 30_000 });
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['incidents'] });
  const undo = () => api.unacknowledgeIncident(id).then(refresh).catch(e => toast.error(`Undo failed: ${errorMessage(e)}`));
  const ack = useMutation({
    mutationFn: () => api.acknowledgeIncident(id),
    onSuccess: () => {
      void refresh();
      toast.success('Incident acknowledged', { label: 'Undo', onClick: () => void undo() });
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const i = data?.incident;
  const link = i && subjectLink(i);
  return (
    <DetailPanel title={i?.title ?? 'Incident'} expanded={expanded} onToggleExpand={onToggleExpand} onClose={onClose}>
      {isLoading ? <SkeletonTable cols={2} rows={5} /> : !data || !i ? (
        <p className={styles.muted}>This incident no longer exists.</p>
      ) : (
        <div className={styles.panel}>
          <p className={styles.detail}>{i.detail}</p>
          <dl className={styles.facts}>
            <dt>Status</dt><dd>{i.resolvedAt ? `Resolved ${formatDateTime(i.resolvedAt)}` : 'Open'}</dd>
            <dt>Started</dt><dd>{formatDateTime(i.startedAt)} ({durationOf(i, now)})</dd>
            {i.occurrences > 1 && <><dt>Occurrences</dt><dd>{i.occurrences}, less than 5 minutes apart</dd></>}
            {i.inMaintenance && <><dt>Maintenance</dt><dd>Happened during a maintenance window</dd></>}
            {i.acknowledgedAt && <><dt>Acknowledged</dt><dd>{formatDateTime(i.acknowledgedAt)}{i.acknowledgedBy && ` by ${i.acknowledgedBy}`}</dd></>}
            {data.cause && <><dt>Caused by</dt><dd><button type="button" className={styles.link} onClick={() => onOpen(data.cause!.id)}>{data.cause.title}</button></dd></>}
          </dl>
          <div className={styles.actions}>
            {isAdmin && !i.acknowledgedAt && (
              <Button size="small" variant="secondary" disabled={ack.isPending} onClick={() => ack.mutate()}><MdiIcon path={mdiCheck} size={14} /> Acknowledge</Button>
            )}
            {link && <Link className={styles.link} to={link.to}>{link.label}</Link>}
          </div>

          {i.children.length > 0 && (
            <section>
              <h3 className={styles.section}>Caused by this ({i.children.length})</h3>
              <ul className={styles.list}>
                {i.children.map(c => <li key={c.id}><IncidentRow incident={c} now={now} selected={false} onOpen={onOpen} /></li>)}
              </ul>
            </section>
          )}
          {data.affectedClients.length > 0 && (
            <section>
              <h3 className={styles.section}><MdiIcon path={mdiAccountOffOutline} size={14} /> Clients that disconnected ({i.affectedClients})</h3>
              <div className={styles.clients}>
                {data.affectedClients.map(c => <Link key={c.id} className={styles.link} to={`/clients?client=${c.id}`}>{c.name}</Link>)}
              </div>
            </section>
          )}
          <section>
            <h3 className={styles.section}>Configuration changes shortly before</h3>
            {data.configChanges.length === 0
              ? <p className={styles.muted}>None recorded in the hour before this started.</p>
              : <ConfigChangeList sets={data.configChanges} showDevice />}
          </section>
        </div>
      )}
    </DetailPanel>
  );
}
