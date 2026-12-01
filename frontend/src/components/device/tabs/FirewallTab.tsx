import { Fragment, useMemo, useState } from 'react';
import { useQuery, keepPreviousData } from '@tanstack/react-query';
import { api, type DeviceDto, type FirewallRuleDto } from '../../../api';
import { Card, Notice, SearchInput, SegmentedControl, SkeletonTable, formatDeviceType } from '../../ui';
import { SortableHeader } from '../../SortableHeader';
import { TimeRangeSelector, useTimeRange, formatTimeRange, pollIntervalFor } from '../../TimeRangeSelector';
import { formatBytes, compareSortValues } from '../../../utils';
import { areaCopy } from '../areaCopy';
import { AreaState, DetailGrid, ExpandButton, FreshnessLabel, UsageBar, useExpanded } from '../shared';
import { formatCount, formatDate, formatDateTime, secondsSince } from '../deviceInsights';
import styles from '../device.module.css';

type View = 'order' | 'top' | 'never';
type SortKey = 'position' | 'chain' | 'action' | 'hits' | 'bytes' | 'packets';

const actionText = (r: FirewallRuleDto) => (r.action === 'jump' && r.jumpTarget ? `jump → ${r.jumpTarget}` : r.action);

export function FirewallTab({ device }: { device: DeviceDto }) {
  const [hours, setHours] = useTimeRange();
  const { data, isLoading, error, refetch } = useQuery({
    queryKey: ['device-firewall', device.id, hours],
    queryFn: () => api.getDeviceFirewall(device.id, hours),
    refetchInterval: Math.max(60_000, pollIntervalFor(hours)),
    placeholderData: keepPreviousData,
  });
  const [view, setView] = useState<View>('order');
  const [q, setQ] = useState('');
  const [sortKey, setSortKey] = useState<SortKey>('hits');
  const [sortDir, setSortDir] = useState<'asc' | 'desc'>('desc');
  const [open, toggle] = useExpanded();
  const range = formatTimeRange(hours);
  const rules = useMemo(() => data?.rules ?? [], [data]);
  const neverCount = rules.filter(r => r.neverHit).length;

  const rows = useMemo(() => {
    const match = (r: FirewallRuleDto) => !q || [r.chain, r.action, r.summary, r.comment ?? ''].some(v => v.toLowerCase().includes(q.toLowerCase()));
    let list = rules.filter(match);
    if (view === 'never') list = list.filter(r => r.neverHit);
    if (view === 'top') {
      return list.filter(r => !r.disabled).sort((a, b) => (b.packetsWindow ?? 0) - (a.packetsWindow ?? 0)).slice(0, 20);
    }
    if (view === 'never' && sortKey !== 'hits') {
      const v = (r: FirewallRuleDto) => sortKey === 'chain' ? r.chain : sortKey === 'action' ? r.action : r.position;
      list = [...list].sort((a, b) => compareSortValues(v(a), v(b), sortDir));
    }
    return list;
  }, [rules, q, view, sortKey, sortDir]);

  const total = data?.totalHitsWindow ?? 0;
  const days = Math.floor((secondsSince(data?.watchingSince) ?? 0) / 86_400);
  const sortable = view === 'never';

  function toggleSort(k: SortKey) {
    if (sortKey === k) setSortDir(d => (d === 'asc' ? 'desc' : 'asc'));
    else { setSortKey(k); setSortDir('asc'); }
  }
  const header = (label: string, id: SortKey, className?: string, align?: 'right') => (
    <SortableHeader label={label} sortId={id} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} className={className} align={align} disabled={!sortable} />
  );

  return (
    <AreaState meta={data?.meta} copy={areaCopy('firewall', formatDeviceType(device.deviceType))} loading={isLoading} error={error} onRetry={() => refetch()} skeleton={<SkeletonTable cols={8} />}>
      <div className={styles.stack}>
        <div className={styles.toolbar}>
          <SegmentedControl
            options={[{ value: 'order', label: 'In order' }, { value: 'top', label: 'Top hits' }, { value: 'never', label: `Never hit (${neverCount})` }]}
            value={view}
            onChange={setView}
            aria-label="Rule view"
          />
          <span className={styles.secondary} id="fw-hits-in">Hits in</span>
          <TimeRangeSelector value={hours} onChange={setHours} />
          <span className={styles.toolbarEnd}>
            <SearchInput value={q} onChange={setQ} placeholder="Search rules…" aria-label="Search rules" />
            <FreshnessLabel updatedAt={data?.meta.updatedAt} intervalSeconds={60} deviceOnline={device.status === 'Online'} />
          </span>
        </div>
        {data?.countersResetAt && <Notice tone="info">Counters were reset on {formatDateTime(data.countersResetAt)}. Hits before that aren't counted.</Notice>}
        {view === 'never' && neverCount > 0 && (
          <Notice tone="info">
            {neverCount} rules haven't matched any packet since MikroNet started watching on {formatDate(data?.watchingSince)} ({days} days). Check before removing: some rules only match rare events, like failover or attacks.
            {days < 7 && <> Watching for only {days} days. Wait longer before drawing conclusions.</>}
          </Notice>
        )}
        {data && data.totalHitsWindow == null && <Notice tone="info">Hits appear after two readings, about 2 minutes.</Notice>}
        <Card>
          {view === 'order' && <p className={`${styles.small} ${styles.muted}`}>Rules are shown in router order</p>}
          {rows.length === 0 ? <p className={styles.secondary}>No rules match</p> : (
            <div className={styles.tableWrap}>
              <table className={styles.table} aria-label="Filter rules">
                <thead>
                  <tr>
                    {header('#', 'position', undefined, 'right')}
                    {header('Chain', 'chain', styles.hideMobile)}
                    {header('Action', 'action', styles.hideMobile)}
                    <th className={styles.hideMobile}>Match</th>
                    <th className={styles.phoneOnly}>Rule</th>
                    <th className={styles.hideMobile}>Comment</th>
                    <th className={styles.right}>Hits ({range})</th>
                    {view === 'top' && <th className={styles.hideMobile}>Share of all filter hits</th>}
                    <th className={`${styles.hideMobile} ${styles.right}`}>Bytes ({range})</th>
                    <th className={`${styles.hideMobile} ${styles.right}`}>Total packets</th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map(r => (
                    <Fragment key={r.id}>
                      <tr className={r.disabled ? styles.mutedRow : undefined}>
                        <td className={styles.right} style={{ width: 48 }}>{r.position}</td>
                        <td className={styles.hideMobile}>{r.chain}</td>
                        <td className={styles.hideMobile}><span className={styles.badgeNeutral} style={{ marginLeft: 0 }}>{actionText(r)}</span></td>
                        <td className={styles.hideMobile} title={r.summary}>
                          {r.summary}
                          {r.disabled && <span className={styles.badgeNeutral}>Disabled</span>}
                          {r.dynamic && <span className={styles.badgeNeutral}>Dynamic</span>}
                        </td>
                        <td className={styles.phoneOnly}>
                          <ExpandButton expanded={open.has(r.id)} onToggle={() => toggle(r.id)} label={`Rule ${r.position}`}>{actionText(r)} · {r.chain}</ExpandButton>
                          <div className={`${styles.small} ${styles.muted}`} style={{ overflow: 'hidden', textOverflow: 'ellipsis' }}>{r.summary}</div>
                        </td>
                        <td className={styles.hideMobile} title={r.comment ?? ''}>{r.comment ?? '—'}</td>
                        <td className={styles.right}>{r.packetsWindow == null ? '—' : formatCount(r.packetsWindow)}</td>
                        {view === 'top' && <td className={styles.hideMobile}>{total > 0 && <UsageBar value={r.packetsWindow ?? 0} max={total} label={`Rule ${r.position} share of all filter hits`} warnAt={101} />}</td>}
                        <td className={`${styles.hideMobile} ${styles.right}`}>{r.bytesWindow == null ? '—' : formatBytes(r.bytesWindow)}</td>
                        <td className={`${styles.hideMobile} ${styles.right}`}>{formatCount(r.packets)}</td>
                      </tr>
                      {open.has(r.id) && (
                        <tr className={`${styles.detailRow} ${styles.phoneOnly}`}>
                          <td colSpan={10}>
                            <DetailGrid items={[['Comment', r.comment], ['Match', r.summary], [`Bytes (${range})`, r.bytesWindow == null ? '—' : formatBytes(r.bytesWindow)], ['Total packets', formatCount(r.packets)], ['Flags', [r.disabled && 'Disabled', r.dynamic && 'Dynamic'].filter(Boolean).join(', ') || '—']]} />
                          </td>
                        </tr>
                      )}
                    </Fragment>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </Card>
      </div>
    </AreaState>
  );
}
