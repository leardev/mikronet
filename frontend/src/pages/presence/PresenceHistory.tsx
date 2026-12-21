import { useState } from 'react';
import { keepPreviousData, useQuery } from '@tanstack/react-query';
import { Link, useNavigate } from 'react-router';
import { mdiHistory } from '@mdi/js';
import { api, type PresenceStayDto, type StayScope } from '../../api';
import { Card, EmptyState, LoadError, Pagination, SearchInput, SegmentedControl, SkeletonTable } from '../../components/ui';
import { DeviceIcon } from '../../components/DeviceIcon';
import { MdiIcon } from '../../components/MdiIcon';
import { Facts, MobileList, MobileListRow } from '../../components/MobileList';
import { useDebounced } from '../../hooks/useDebounced';
import { useIsMobile } from '../../hooks/useIsMobile';
import { usePageFor } from '../../hooks/usePageFor';
import { useUrlState } from '../../hooks/useUrlState';
import { formatDurationBetween } from '../../utils';
import styles from './PresenceHistory.module.css';

const PAGE_SIZE = 25;

const SCOPES: readonly { value: StayScope; label: string }[] = [
  { value: 'tracked', label: 'Chosen devices' },
  { value: 'all', label: 'All devices' },
];

type Days = '1' | '7' | '30';
const DAYS: readonly { value: Days; label: string }[] = [
  { value: '1', label: '24 hours' },
  { value: '7', label: '7 days' },
  { value: '30', label: '30 days' },
];

/** "Mon, 21 Dec, 14:32": the history spans weeks, so the date is always there. `compact` (mobile) leaves out the weekday. */
const formatTime = (iso: string, compact = false) =>
  new Date(iso).toLocaleString([], { weekday: compact ? undefined : 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });

const duration = (s: PresenceStayDto) => formatDurationBetween(s.from, s.to ?? new Date().toISOString());
const clientLink = (s: PresenceStayDto) => `/clients?client=${s.clientId}&tab=sessions`;
const rowKey = (s: PresenceStayDto) => `${s.clientId}-${s.from}`;

function Ongoing({ label }: { label: string }) {
  return <span className={styles.ongoing}><span className={styles.dot} aria-hidden="true" />{label}</span>;
}

/** When each device was home, latest arrival first: the ones on "Who's home", or every known device. */
export function PresenceHistory({ awayAfterMinutes }: { awayAfterMinutes: number | undefined }) {
  const isMobile = useIsMobile();
  const navigate = useNavigate();
  const [scopeParam, setScope] = useUrlState<StayScope>('scope', 'tracked');
  const scope: StayScope = scopeParam === 'all' ? 'all' : 'tracked';
  const [daysParam, setDays] = useUrlState<Days>('days', '7');
  const days = DAYS.find(d => d.value === daysParam) ?? DAYS[1];
  const [search, setSearch] = useState('');
  const term = useDebounced(search.trim(), 300);
  const [page, setPage] = usePageFor(`${scope}|${days.value}|${term}`);

  const { data, isLoading, isPlaceholderData, error, refetch } = useQuery({
    // Under the page's 'presence' key, so changing "Away after" refreshes it
    queryKey: ['presence', 'stays', scope, days.value, term, page],
    queryFn: () => api.getPresenceStays({ scope, hours: Number(days.value) * 24, search: term || undefined, page, pageSize: PAGE_SIZE }),
    // New arrivals are on the first page
    refetchInterval: page === 1 ? 60_000 : false,
    placeholderData: keepPreviousData,
  });

  // "Home" is only said of the devices chosen for it, not of a printer
  const ongoing = <Ongoing label={scope === 'tracked' ? 'Still home' : 'Connected'} />;
  const count = data && `${data.total} ${data.total === 1 ? 'stay' : 'stays'}`;

  return (
    <Card title="History">
      <div className={styles.toolbar}>
        <SegmentedControl options={SCOPES} value={scope} onChange={setScope} aria-label="Devices" />
        <SegmentedControl options={DAYS} value={days.value} onChange={v => setDays(v)} aria-label="Time range" />
        <SearchInput
          className={styles.search}
          placeholder="Search device, person or MAC"
          aria-label="Search the history"
          value={search}
          onChange={setSearch}
          loading={isPlaceholderData}
        />
      </div>

      {isLoading ? (
        <SkeletonTable cols={6} rows={8} />
      ) : error && !data ? (
        <LoadError what="the presence history" error={error} onRetry={() => void refetch()} />
      ) : !data || data.total === 0 ? (
        <EmptyState
          icon={<MdiIcon path={mdiHistory} size={24} />}
          title={term ? `Nothing matches "${term}"` : `Nothing recorded in the last ${days.label}`}
          description={term
            ? days.value === '30' ? 'Try another name or MAC address.' : 'Try another name, or a longer time range.'
            : scope === 'tracked'
              ? 'Only the devices chosen for Who\u2019s home are listed. Switch to All devices to see the others.'
              : 'Devices appear here once they connect to the network.'}
        />
      ) : (
        <>
          {awayAfterMinutes !== undefined && (
            <p className={styles.hint}>Gaps of up to {awayAfterMinutes} minutes don&apos;t count as leaving.</p>
          )}
          {isMobile ? (
            <MobileList label="Presence history">
              {data.items.map(s => (
                <MobileListRow
                  key={rowKey(s)}
                  leading={<DeviceIcon icon={s.icon} size={18} labelled />}
                  title={s.name}
                  titleSuffix={s.person}
                  subtitle={<Facts items={[formatTime(s.from, true), s.to ? `to ${formatTime(s.to, true)}` : ongoing]} />}
                  value={duration(s)}
                  onClick={() => navigate(clientLink(s))}
                />
              ))}
            </MobileList>
          ) : (
            <div className={styles.tableWrap}>
              <table className={styles.table}>
                <thead>
                  <tr>
                    <th>Device</th>
                    <th>Person</th>
                    <th>MAC address</th>
                    <th>Arrived</th>
                    <th>Left</th>
                    <th>Duration</th>
                  </tr>
                </thead>
                <tbody>
                  {data.items.map(s => (
                    <tr key={rowKey(s)}>
                      <td>
                        <Link to={clientLink(s)} className={styles.device}>
                          <DeviceIcon icon={s.icon} size={16} labelled />
                          <span className={styles.deviceName} title={s.name}>{s.name}</span>
                        </Link>
                      </td>
                      <td>{s.person ?? '—'}</td>
                      <td className={styles.mac}>{s.macAddress}</td>
                      <td>{formatTime(s.from)}</td>
                      <td>{s.to ? formatTime(s.to) : ongoing}</td>
                      <td>{duration(s)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          <Pagination page={page} totalPages={Math.ceil(data.total / PAGE_SIZE)} onChange={setPage} summary={count} />
        </>
      )}
    </Card>
  );
}
