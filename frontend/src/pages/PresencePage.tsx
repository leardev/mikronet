import { keepPreviousData, useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { Link } from 'react-router';
import { mdiHomeAccount } from '@mdi/js';
import { api, errorMessage, type PresencePersonDto } from '../api';
import { Card, EmptyState, LoadError, SegmentedControl, Select, SkeletonChart, SkeletonTable, Tabs } from '../components/ui';
import { MdiIcon } from '../components/MdiIcon';
import { PageHeader } from '../components/PageHeader';
import { DeviceIcon } from '../components/DeviceIcon';
import { useUrlState } from '../hooks/useUrlState';
import { useAuth } from '../hooks/useAuth';
import { useToast } from '../hooks/useToast';
import { formatWhen } from '../utils';
import { PresenceHistory } from './presence/PresenceHistory';
import { PresenceTimeline } from './presence/PresenceTimeline';
import styles from './PresencePage.module.css';

type Range = '24h' | '7d';
const RANGE_HOURS: Record<Range, number> = { '24h': 24, '7d': 168 };
const RANGE_OPTIONS = [{ value: '24h' as Range, label: '24 hours' }, { value: '7d' as Range, label: '7 days' }] as const;
const AWAY_OPTIONS = [5, 10, 15, 30, 60, 120];
const PRESENCE_KEY = 'presence';

type View = 'now' | 'history';
const VIEWS = [{ id: 'now' as View, label: 'Now' }, { id: 'history' as View, label: 'History' }] as const;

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
            ) : data && <PresenceTimeline data={data} />}
          </Card>
        )}
      </>}
    </div>
  );
}
