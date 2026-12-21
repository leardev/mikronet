import { keepPreviousData, useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Link } from 'react-router';
import { mdiHomeAccount } from '@mdi/js';
import { api, errorMessage, type PresenceInterval, type PresencePersonDto } from '../api';
import { Card, EmptyState, LoadError, SegmentedControl, Select, SkeletonChart, SkeletonTable, Tabs } from '../components/ui';
import { MdiIcon } from '../components/MdiIcon';
import { PageHeader } from '../components/PageHeader';
import { DeviceIcon } from '../components/DeviceIcon';
import { useUrlState } from '../hooks/useUrlState';
import { useAuth } from '../hooks/useAuth';
import { useToast } from '../hooks/useToast';
import { PresenceHistory } from './presence/PresenceHistory';
import styles from './PresencePage.module.css';

type Range = '24h' | '7d';
const RANGE_HOURS: Record<Range, number> = { '24h': 24, '7d': 168 };
const RANGE_OPTIONS = [{ value: '24h' as Range, label: '24 hours' }, { value: '7d' as Range, label: '7 days' }] as const;
const AWAY_OPTIONS = [5, 10, 15, 30, 60, 120];
const PRESENCE_KEY = 'presence';

type View = 'now' | 'history';
const VIEWS = [{ id: 'now' as View, label: 'Now' }, { id: 'history' as View, label: 'History' }] as const;

/** "14:32" today, "Mon 14:32" within a week, else the date. */
function formatWhen(iso: string, now = Date.now()): string {
  const d = new Date(iso);
  const time = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  if (new Date(now).toDateString() === d.toDateString()) return time;
  if (now - d.getTime() < 6 * 86_400_000) return `${d.toLocaleDateString([], { weekday: 'short' })} ${time}`;
  return d.toLocaleDateString([], { day: 'numeric', month: 'short' });
}

function describeIntervals(intervals: PresenceInterval[], to: string): string {
  if (intervals.length === 0) return 'Not at home in this range';
  return 'At home ' + intervals.map(i => `${formatWhen(i.from)} to ${i.to === to ? 'now' : formatWhen(i.to)}`).join(', ');
}

function Timeline({ person, from, to }: { person: PresencePersonDto; from: string; to: string }) {
  const start = new Date(from).getTime();
  const span = new Date(to).getTime() - start;
  const label = describeIntervals(person.intervals, to);
  return (
    <div className={styles.timelineRow}>
      <span className={styles.timelineName} title={person.name}>{person.name}</span>
      <div className={styles.timelineBar} role="img" aria-label={`${person.name}: ${label}`} title={label}>
        {person.intervals.map(i => {
          const left = ((new Date(i.from).getTime() - start) / span) * 100;
          const width = Math.max(((new Date(i.to).getTime() - new Date(i.from).getTime()) / span) * 100, 0.4);
          return <span key={i.from} className={styles.timelineSegment} style={{ left: `${left}%`, width: `${width}%` }} />;
        })}
      </div>
    </div>
  );
}

function PersonRow({ person }: { person: PresencePersonDto }) {
  const since = person.since ? formatWhen(person.since) : null;
  return (
    <li className={styles.person}>
      <span className={`${styles.statusDot} ${person.home ? styles.home : styles.away}`} aria-hidden="true" />
      <div className={styles.personMain}>
        <span className={styles.personName}>{person.name}</span>
        <span className={styles.personStatus}>
          {person.home ? 'Home' : 'Away'}{since && ` since ${since}`}
        </span>
      </div>
      <ul className={styles.devices} aria-label={`Devices of ${person.name}`}>
        {person.devices.map(d => (
          <li key={d.clientId}>
            <Link to={`/clients?client=${d.clientId}`} className={`${styles.device} ${d.home ? '' : styles.deviceAway}`}>
              <DeviceIcon icon={d.icon} size={14} labelled />
              {d.name}
            </Link>
          </li>
        ))}
      </ul>
    </li>
  );
}

/** "Who's home": the devices an admin opted in, grouped by person, from the existing client sessions. */
export function PresencePage() {
  const isAdmin = useAuth().role === 'admin';
  const toast = useToast();
  const queryClient = useQueryClient();
  const [rangeParam, setRange] = useUrlState<Range>('range', '24h');
  const range: Range = rangeParam === '7d' ? '7d' : '24h';
  const [viewParam, setView] = useUrlState<View>('tab', 'now');
  const view: View = viewParam === 'history' ? 'history' : 'now';
  const { data, isLoading, error, refetch } = useQuery({
    queryKey: [PRESENCE_KEY, range],
    queryFn: () => api.getPresence(RANGE_HOURS[range]),
    refetchInterval: 30_000,
    // Switching between 24 hours and 7 days keeps the page in place until the new range arrives
    placeholderData: keepPreviousData,
  });
  const awayMut = useMutation({
    mutationFn: (minutes: number) => api.setPresenceAwayMinutes(minutes),
    onSuccess: () => { void queryClient.invalidateQueries({ queryKey: [PRESENCE_KEY] }); toast.success('Saved'); },
    onError: (e) => toast.error(`Couldn't save: ${errorMessage(e)}`),
  });
  const away = data?.awayAfterMinutes;
  const awayOptions = away && !AWAY_OPTIONS.includes(away) ? [...AWAY_OPTIONS, away].sort((a, b) => a - b) : AWAY_OPTIONS;
  const empty = data && data.people.length === 0;
  const showTimeline = isLoading || (data !== undefined && data.people.length > 0);

  return (
    <div className={styles.page}>
      <PageHeader title="Who's home" icon={mdiHomeAccount} subtitle="Presence at home, based on devices">
        {view === 'now' && <SegmentedControl options={RANGE_OPTIONS} value={range} onChange={setRange} aria-label="Time range" />}
        {isAdmin && away !== undefined && (
          <Select
            size="small"
            aria-label="Count a device as away after"
            value={String(away)}
            disabled={awayMut.isPending}
            onChange={(e) => awayMut.mutate(Number(e.target.value))}
          >
            {awayOptions.map(m => <option key={m} value={m}>Away after {m} min</option>)}
          </Select>
        )}
      </PageHeader>

      <Tabs items={VIEWS} value={view} onChange={setView} />

      {view === 'history' ? <PresenceHistory awayAfterMinutes={away} /> : <>
        <Card title="People">
          {isLoading ? (
            <SkeletonTable cols={3} rows={3} />
          ) : error && !data ? (
            <LoadError what="who's home" error={error} onRetry={() => void refetch()} />
          ) : empty ? (
            <EmptyState
              icon={<MdiIcon path={mdiHomeAccount} size={24} />}
              title="No devices on Who's home yet"
              description={isAdmin
                ? "Open a phone under Clients and turn on \u201cShow this device on Who's home\u201d. Only do this with the owner's consent."
                : 'An administrator chooses the devices shown here.'}
            />
          ) : data && (
            <>
              <p className={styles.intro}>
                A device counts as home while it&apos;s connected and for {data.awayAfterMinutes} minutes after it was last seen.
                Phones must use a fixed Wi-Fi address on this network; a private (rotating) address shows up as a new device.
              </p>
              <ul className={styles.people}>
                {data.people.map(p => <PersonRow key={p.key} person={p} />)}
              </ul>
            </>
          )}
        </Card>

        {showTimeline && (
          <Card title={range === '7d' ? 'Last 7 days' : 'Last 24 hours'}>
            {isLoading ? (
              <SkeletonChart height={120} />
            ) : data && (
              <div className={styles.timeline}>
                {data.people.map(p => <Timeline key={p.key} person={p} from={data.from} to={data.to} />)}
                <div className={styles.timelineAxis} aria-hidden="true">
                  <span>{formatWhen(data.from)}</span>
                  <span>now</span>
                </div>
              </div>
            )}
          </Card>
        )}
      </>}
    </div>
  );
}
