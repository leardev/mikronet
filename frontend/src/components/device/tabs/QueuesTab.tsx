import { Fragment, useMemo, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api, type DeviceDto, type QueueDto } from '../../../api';
import { Card, FilterChip, SearchInput, SegmentedControl, SkeletonTable, formatDeviceType } from '../../ui';
import { SortableHeader } from '../../SortableHeader';
import { areaCopy } from '../areaCopy';
import { AreaState, DetailGrid, ExpandButton, FreshnessLabel, UsageBar, useExpanded } from '../shared';
import { formatBitsShort, formatCount } from '../deviceInsights';
import { compareSortValues } from '../../../utils';
import styles from '../device.module.css';
import qs from './QueuesTab.module.css';

type View = 'simple' | 'tree';
type SortKey = 'order' | 'name' | 'usage' | 'dropped';

const pctOf = (rate: number | null, limit: number | null) => (rate != null && limit ? (rate / limit) * 100 : null);

function Usage({ rate, limit, label }: { rate: number | null; limit: number | null; label: string }) {
  if (!limit) return <span>{formatBitsShort(rate)}</span>;
  const pct = pctOf(rate, limit) ?? 0;
  return (
    <span className={qs.usageCell}>
      <UsageBar value={rate ?? 0} max={limit} label={label} text={formatBitsShort(rate)} />
      {pct >= 98 && <span className={qs.atLimit}>at limit</span>}
    </span>
  );
}

export function QueuesTab({ device }: { device: DeviceDto }) {
  const { data, isLoading, error, refetch } = useQuery({ queryKey: ['device-queues', device.id], queryFn: () => api.getDeviceQueues(device.id), refetchInterval: 30_000 });
  const simple = useMemo(() => data?.simple.items ?? [], [data]);
  const tree = useMemo(() => data?.tree.items ?? [], [data]);
  const [viewRaw, setView] = useState<View>('simple');
  const view: View = viewRaw === 'simple' && simple.length === 0 && tree.length > 0 ? 'tree' : viewRaw;
  const [q, setQ] = useState('');
  const [nearOnly, setNearOnly] = useState(false);
  const [sortKey, setSortKey] = useState<SortKey>('order');
  const [sortDir, setSortDir] = useState<'asc' | 'desc'>('asc');
  const [open, toggle] = useExpanded();

  const usage = (x: QueueDto) => Math.max(x.usageDownPct ?? x.usagePct ?? 0, x.usageUpPct ?? 0);
  const rows = useMemo(() => {
    const list = (view === 'simple' ? simple : tree)
      .filter(x => !q || [x.name, x.target ?? '', x.comment ?? ''].some(v => v.toLowerCase().includes(q.toLowerCase())))
      .filter(x => !nearOnly || usage(x) >= 90);
    if (sortKey === 'order') return list;
    const v = (x: QueueDto) => sortKey === 'name' ? x.name.toLowerCase() : sortKey === 'usage' ? usage(x) : x.droppedLastHour ?? 0;
    return [...list].sort((a, b) => compareSortValues(v(a), v(b), sortDir));
  }, [view, simple, tree, q, nearOnly, sortKey, sortDir]);

  function toggleSort(k: SortKey) {
    if (sortKey === k) setSortDir(d => (d === 'asc' ? 'desc' : 'asc'));
    else { setSortKey(k); setSortDir(k === 'name' ? 'asc' : 'desc'); }
  }
  const header = (label: string, id: SortKey, className?: string, align?: 'right') => (
    <SortableHeader label={label} sortId={id} sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} className={className} align={align} />
  );
  const options = [
    ...(simple.length ? [{ value: 'simple' as View, label: `Simple queues (${simple.length})` }] : []),
    ...(tree.length ? [{ value: 'tree' as View, label: `Queue tree (${tree.length})` }] : []),
  ];

  return (
    <AreaState meta={data?.meta} copy={areaCopy('queues', formatDeviceType(device.deviceType))} loading={isLoading} error={error} onRetry={() => refetch()} skeleton={<SkeletonTable cols={7} />}>
      <div className={styles.stack}>
        <div className={styles.toolbar}>
          {options.length > 1 ? <SegmentedControl options={options} value={view} onChange={v => { setView(v); setSortKey('order'); }} aria-label="Queue type" /> : <span className={styles.secondary}>{options[0]?.label}</span>}
          <FilterChip active={nearOnly} onClick={() => setNearOnly(v => !v)}>Near limit (≥ 90 %)</FilterChip>
          <span className={styles.toolbarEnd}>
            <SearchInput value={q} onChange={setQ} placeholder="Search queues…" aria-label="Search queues" />
            <FreshnessLabel updatedAt={data?.meta.updatedAt} intervalSeconds={30} deviceOnline={device.status === 'Online'} />
          </span>
        </div>
        <Card>
          {view === 'tree' && sortKey !== 'order' && <p className={`${styles.small} ${styles.muted}`}>Sorted: hierarchy flattened</p>}
          {rows.length === 0 ? <p className={styles.secondary}>No queues match</p> : (
            <div className={styles.tableWrap}>
              <table className={styles.table} aria-label={view === 'simple' ? 'Simple queues' : 'Queue tree'}>
                <thead>
                  {view === 'simple' ? (
                    <tr>
                      {header('Name', 'name')}
                      <th className={styles.hideMobile}>Target</th>
                      <th className={styles.hideMobile} title="Upload and download as seen from the target.">Limit ↓ / ↑</th>
                      {header('Download (avg 30 s)', 'usage', styles.hideMobile)}
                      <th className={styles.hideMobile}>Upload</th>
                      <th className={styles.phoneOnly}>Usage ↓ / ↑</th>
                      {header('Dropped (1 h)', 'dropped', styles.hideMobile, 'right')}
                      <th className={`${styles.hideMobile} ${styles.right}`}>Queued</th>
                    </tr>
                  ) : (
                    <tr>
                      {header('Name', 'name')}
                      <th className={styles.hideMobile}>Parent</th>
                      <th className={styles.hideMobile}>Limit</th>
                      {header('Rate (avg 30 s)', 'usage')}
                      {header('Dropped (1 h)', 'dropped', styles.hideMobile, 'right')}
                      <th className={`${styles.hideMobile} ${styles.right}`}>Queued</th>
                    </tr>
                  )}
                </thead>
                <tbody>
                  {rows.map(x => {
                    const depth = view === 'tree' && sortKey === 'order' ? x.depth ?? 0 : 0;
                    const name = <>{depth > 4 ? '↳ ' : ''}{x.name}{x.disabled && <span className={styles.badgeNeutral}>Disabled</span>}</>;
                    const cols = view === 'simple' ? 8 : 6;
                    return (
                      <Fragment key={x.id}>
                        <tr className={x.disabled ? styles.mutedRow : undefined}>
                          <td style={depth ? { paddingLeft: 14 + Math.min(depth, 4) * 16 } : undefined}>
                            <span className={styles.hideMobile}>{name}</span>
                            <span className={styles.phoneOnly}><ExpandButton expanded={open.has(x.id)} onToggle={() => toggle(x.id)} label={x.name}>{name}</ExpandButton></span>
                          </td>
                          {view === 'simple' ? <>
                            <td className={`mono ${styles.hideMobile}`}>{x.target ?? '—'}</td>
                            <td className={styles.hideMobile}>{x.maxLimitDown || x.maxLimitUp ? `${formatBitsShort(x.maxLimitDown)} / ${formatBitsShort(x.maxLimitUp)}` : 'No limit'}</td>
                            <td className={styles.hideMobile}><Usage rate={x.rateDown} limit={x.maxLimitDown} label={`${x.name} download usage`} /></td>
                            <td className={styles.hideMobile}><Usage rate={x.rateUp} limit={x.maxLimitUp} label={`${x.name} upload usage`} /></td>
                            <td className={styles.phoneOnly}>
                              {x.maxLimitDown || x.maxLimitUp ? <span className={qs.miniBars}>
                                <Usage rate={x.rateDown} limit={x.maxLimitDown} label={`${x.name} download usage`} />
                                <Usage rate={x.rateUp} limit={x.maxLimitUp} label={`${x.name} upload usage`} />
                              </span> : 'No limit'}
                            </td>
                          </> : <>
                            <td className={styles.hideMobile}>{x.parent ?? '—'}</td>
                            <td className={styles.hideMobile}>{x.maxLimitDown ? formatBitsShort(x.maxLimitDown) : 'No limit'}</td>
                            <td><Usage rate={x.rateDown} limit={x.maxLimitDown} label={`${x.name} usage`} /></td>
                          </>}
                          <td className={`${styles.hideMobile} ${styles.right}`}>{formatCount(x.droppedLastHour)}</td>
                          <td className={`${styles.hideMobile} ${styles.right}`}>{formatCount(x.queuedPackets)}</td>
                        </tr>
                        {open.has(x.id) && (
                          <tr className={`${styles.detailRow} ${styles.phoneOnly}`}>
                            <td colSpan={cols}>
                              <DetailGrid items={[
                                [view === 'simple' ? 'Target' : 'Parent', view === 'simple' ? x.target : x.parent],
                                ['Limit', view === 'simple' ? (x.maxLimitDown || x.maxLimitUp ? `${formatBitsShort(x.maxLimitDown)} / ${formatBitsShort(x.maxLimitUp)}` : 'No limit') : (x.maxLimitDown ? formatBitsShort(x.maxLimitDown) : 'No limit')],
                                ['Dropped (1 h)', formatCount(x.droppedLastHour)],
                                ['Queued', formatCount(x.queuedPackets)],
                              ]} />
                            </td>
                          </tr>
                        )}
                      </Fragment>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </Card>
      </div>
    </AreaState>
  );
}
