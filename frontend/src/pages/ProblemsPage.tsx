import { useCallback, useEffect, useState } from 'react';
import { Link } from 'react-router';
import { keepPreviousData, useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { mdiAccountOffOutline, mdiAlert, mdiAlertOctagon, mdiBellAlertOutline, mdiCheck, mdiCheckCircleOutline, mdiShieldAlertOutline, mdiWrenchClock } from '@mdi/js';
import { api, ApiError, errorMessage, type Problem, type ProblemStatus } from '../api';
import { LIVE_FALLBACK_MS } from '../liveEvents';
import { ConfigChangeList } from '../components/ConfigChanges';
import { DetailPanel } from '../components/DetailPanel';
import { formatDateTime, issueLink } from '../components/device/deviceInsights';
import { useIsAdmin, useTick } from '../components/device/shared';
import { MdiIcon } from '../components/MdiIcon';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { TimeRangeSelector, useTimeRange } from '../components/TimeRangeSelector';
import { Button, Card, EmptyState, LoadError, Notice, SegmentedControl, SkeletonTable, StatusBadge } from '../components/ui';
import { useModules } from '../hooks/useModules';
import { useToast } from '../hooks/useToast';
import { useDetailSelection, useSetUrlState, useUrlNumberState, useUrlState } from '../hooks/useUrlState';
import { formatDurationBetween } from '../utils';
import styles from './ProblemsPage.module.css';

const TYPE_LABEL: Record<Problem['type'], string> = {
  'device-down': 'Device',
  'device-issue': 'Device issue',
  latency: 'Latency',
  watchdog: 'Watchdog',
  internet: 'Internet',
};

const STATUSES: { value: ProblemStatus; label: string }[] = [
  { value: 'open', label: 'Open' },
  { value: 'resolved', label: 'Resolved' },
  { value: 'all', label: 'All' },
];

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`;

/** Where to look at what the problem is about. */
function subjectLink(i: Problem): { to: string; label: string } | null {
  if (i.deviceId) return { to: i.tab ? issueLink(i.deviceId, i.tab, i.itemParam) : `/devices/${i.deviceId}`, label: `Open ${i.deviceName ?? 'device'}` };
  if (i.type === 'watchdog') return { to: '/watchdog', label: 'Open Watchdog' };
  return { to: '/', label: 'Show latency' };
}

function SeverityIcon({ problem: i }: { problem: Problem }) {
  const label = `${i.resolvedAt ? 'Resolved, ' : ''}${i.severity}`;
  return (
    <span className={i.resolvedAt ? styles.resolved : i.severity === 'critical' ? styles.critical : styles.warning} title={label}>
      <MdiIcon path={i.resolvedAt ? mdiCheckCircleOutline : i.severity === 'critical' ? mdiAlertOctagon : mdiAlert} size={18} />
      <span className="sr-only">{label}</span>
    </span>
  );
}

/** Every operational problem of the network in one list; effects are folded into their cause. Security findings stay on the Security page. */
export function ProblemsPage() {
  const [hours, setHours] = useTimeRange();
  const [statusParam, setStatus] = useUrlState<ProblemStatus>('status', 'open');
  const status = statusParam ?? 'open';
  const [selectedId] = useUrlNumberState('problem');
  const detail = useDetailSelection();
  const alertLink = useAlertLink();
  const [expanded, setExpanded] = useState(false);
  const now = useTick(30_000);

  const { data, isLoading, error, refetch } = useQuery({
    queryKey: ['problems', 'list', status, hours],
    queryFn: () => api.getProblems(status, hours),
    refetchInterval: LIVE_FALLBACK_MS,
    placeholderData: keepPreviousData,
  });

  return (
    <div className={styles.page}>
      <PageHeader title="Problems" icon={mdiBellAlertOutline} subtitle="Outages, device issues and failing checks, grouped by cause">
        {status !== 'open' && <TimeRangeSelector value={hours} onChange={setHours} />}
        <RefreshButton queryKeys={['problems']} />
      </PageHeader>

      <SegmentedControl aria-label="Status" options={STATUSES} value={status} onChange={setStatus} />
      <SecurityNotice />
      {alertLink.pending && <Notice>Opening the problem from this alert…</Notice>}
      {alertLink.error && (
        <Notice
          tone="warning"
          title="The problem from this alert can't be shown"
          actions={<Button size="small" variant="secondary" onClick={alertLink.dismiss}>Dismiss</Button>}
        >
          {alertLink.error instanceof ApiError && alertLink.error.status === 404
            ? 'It isn\'t recorded yet, or it was deleted. Problems are recorded a few seconds after their alert and kept as long as Device Events in Settings.'
            : errorMessage(alertLink.error)}
        </Notice>
      )}

      <div className={`${styles.split} ${selectedId !== null ? (expanded ? styles.splitExpanded : styles.splitOpen) : ''}`}>
        <Card>
          {isLoading ? <SkeletonTable cols={4} rows={6} /> : error && !data ? (
            <LoadError what="problems" error={error} onRetry={() => void refetch()} />
          ) : !data?.items.length ? (
            <EmptyState
              icon={<MdiIcon path={mdiCheckCircleOutline} size={32} />}
              title={status === 'open' ? 'No open problems' : 'No problems in this time range'}
              description="Device outages and issues, latency, failing watchdog checks and internet outages appear here."
            />
          ) : (
            <ul className={styles.list} aria-label="Problems">
              {data.items.map(i => (
                <li key={i.id}>
                  <ProblemRow
                    problem={i}
                    now={now}
                    selected={i.id === selectedId}
                    onOpen={id => detail.open({ problem: String(id), key: null, at: null })}
                  />
                </li>
              ))}
            </ul>
          )}
          {data?.truncated && <p className={styles.muted}>Only the newest problems are shown. Choose a shorter time range to see the rest.</p>}
        </Card>

        {selectedId !== null && (
          <ProblemPanel
            key={selectedId}
            id={selectedId}
            now={now}
            expanded={expanded}
            onToggleExpand={() => setExpanded(e => !e)}
            onOpen={id => detail.open({ problem: String(id), key: null, at: null })}
            onClose={() => detail.close({ problem: null })}
          />
        )}
      </div>
    </div>
  );
}

/**
 * Alert messages link here with the problem's key and the alert's time, because an alert can go out before its
 * problem is recorded. Opens the problem once it is found, listing resolved ones too when it is resolved. The
 * lookup is refreshed with the other problem queries, so a problem recorded after the link was opened still opens.
 */
function useAlertLink(): { pending: boolean; error: Error | null; dismiss: () => void } {
  const [key] = useUrlState('key');
  const [at] = useUrlState('at');
  const setUrlState = useSetUrlState();
  const { data, error, isPending } = useQuery({
    queryKey: ['problems', 'lookup', key, at],
    queryFn: () => api.findProblem(key!, at),
    enabled: key !== null,
    retry: (count, e) => !(e instanceof ApiError && e.status === 404) && count < 2,
  });
  useEffect(() => {
    if (data) setUrlState({ problem: String(data.id), key: null, at: null, ...(data.resolved && { status: 'all' }) });
  }, [data, setUrlState]);
  const dismiss = useCallback(() => setUrlState({ key: null, at: null }), [setUrlState]);
  return { pending: key !== null && isPending, error: key === null ? null : error, dismiss };
}

/** Security findings have their own page; this only says whether any are waiting there. */
function SecurityNotice() {
  const { isEnabled } = useModules();
  const enabled = isEnabled('security') === true;
  // Same query as the sidebar badge
  const { data } = useQuery({ queryKey: ['ids', 'summary', 24], queryFn: () => api.getIdsSummary(24), enabled, refetchInterval: 60_000 });
  const open = data ? data.openCritical + data.openWarning : 0;
  if (!enabled || open === 0) return null;
  return (
    <Notice tone={data!.openCritical > 0 ? 'error' : 'warning'} icon={mdiShieldAlertOutline}>
      {plural(open, 'open security incident')} not acknowledged. <Link className={styles.link} to="/security">Open Security</Link>
    </Notice>
  );
}

function durationOf(i: Problem, now: number): string {
  return formatDurationBetween(i.startedAt, i.resolvedAt ?? new Date(Math.max(now, Date.parse(i.startedAt))).toISOString());
}

function ProblemRow({ problem: i, now, selected, onOpen }: { problem: Problem; now: number; selected: boolean; onOpen: (id: number) => void }) {
  const body = (
    <>
      <SeverityIcon problem={i} />
      <span className={styles.main}>
        <span className={styles.title}>{i.title}</span>
        <span className={styles.meta}>
          <span>{TYPE_LABEL[i.type]}</span>
          {i.children.length > 0 && <span>caused {plural(i.children.length, 'other problem')}</span>}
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
  return <button type="button" className={className} onClick={() => onOpen(i.id)}>{body}</button>;
}

function ProblemPanel({ id, now, expanded, onToggleExpand, onOpen, onClose }: {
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
  const { data, isLoading } = useQuery({ queryKey: ['problems', 'detail', id], queryFn: () => api.getProblem(id), refetchInterval: LIVE_FALLBACK_MS });
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['problems'] });
  const undo = () => api.unacknowledgeProblem(id).then(refresh).catch(e => toast.error(`Undo failed: ${errorMessage(e)}`));
  const ack = useMutation({
    mutationFn: () => api.acknowledgeProblem(id),
    onSuccess: () => {
      void refresh();
      toast.success('Problem acknowledged', { label: 'Undo', onClick: () => void undo() });
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  const i = data?.incident;
  const link = i && subjectLink(i);
  return (
    <DetailPanel title={i?.title ?? 'Problem'} expanded={expanded} onToggleExpand={onToggleExpand} onClose={onClose}>
      {isLoading ? <SkeletonTable cols={2} rows={5} /> : !data || !i ? (
        <p className={styles.muted}>This problem no longer exists.</p>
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
                {i.children.map(c => <li key={c.id}><ProblemRow problem={c} now={now} selected={false} onOpen={onOpen} /></li>)}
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
