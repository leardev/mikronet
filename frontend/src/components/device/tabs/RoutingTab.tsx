import { Fragment } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api, type DeviceDto, type BgpSessionDto, type OspfNeighborDto } from '../../../api';
import { Card, SkeletonTable, formatDeviceType } from '../../ui';
import { formatDuration } from '../../../utils';
import { areaCopy } from '../areaCopy';
import { AreaState, DetailGrid, ExpandButton, FreshnessLabel, StateBadge, useExpanded, useTick } from '../shared';
import { formatCount, secondsSince, shortAge, type UiState } from '../deviceInsights';
import styles from '../device.module.css';

function bgpBadge(s: BgpSessionDto): { state: UiState; text: string } {
  if (s.uiState === 'disabled') return { state: 'disabled', text: 'Disabled' };
  if (s.uiState === 'established') return { state: 'normal', text: 'Established' };
  const raw = s.state.charAt(0).toUpperCase() + s.state.slice(1);
  return { state: 'critical', text: `Down (${raw})` };
}

function ospfBadge(n: OspfNeighborDto): { state: UiState; text: string } {
  switch (n.uiState) {
    case 'full': return { state: 'normal', text: 'Full' };
    case 'two_way': return { state: 'normal', text: '2-Way' };
    case 'lost': return { state: 'critical', text: 'Lost' };
    default: return { state: 'warning', text: `Forming (${n.state})` };
  }
}

export function RoutingTab({ device }: { device: DeviceDto }) {
  const { data, isLoading, error, refetch } = useQuery({ queryKey: ['device-routing', device.id], queryFn: () => api.getDeviceRouting(device.id), refetchInterval: 30_000 });
  const [open, toggle] = useExpanded();
  useTick(10_000);
  const sessions = data?.bgp.sessions ?? [];
  const neighbors = data?.ospf.neighbors ?? [];
  const summary = [
    sessions.length > 0 && `BGP ${sessions.filter(s => s.uiState === 'established').length} of ${sessions.length} established`,
    neighbors.length > 0 && `OSPF ${neighbors.length} neighbor${neighbors.length === 1 ? '' : 's'}`,
  ].filter(Boolean).join(' · ');

  return (
    <AreaState meta={data?.meta} copy={areaCopy('routing', formatDeviceType(device.deviceType))} loading={isLoading} error={error} onRetry={() => refetch()} skeleton={<Card><SkeletonTable cols={6} /></Card>}>
      <div className={styles.stack}>
        <div className={styles.toolbar}>
          <span className={styles.secondary}>{summary}</span>
          <span className={styles.toolbarEnd}><FreshnessLabel updatedAt={data?.meta.updatedAt} intervalSeconds={30} deviceOnline={device.status === 'Online'} /></span>
        </div>
        {sessions.length > 0 && (
          <Card title={`BGP sessions (${sessions.length})`}>
            <div className={styles.tableWrap}>
              <table className={styles.table} aria-label="BGP sessions">
                <thead><tr><th className={styles.colNarrow} style={{ width: 150 }}>State</th><th>Name</th><th className={styles.hideMobile}>Remote address</th><th className={styles.hideMobile}>Remote AS</th><th>Uptime</th><th className={`${styles.hideMobile} ${styles.right}`}>Prefixes RX / TX</th></tr></thead>
                <tbody>
                  {sessions.map(s => {
                    const b = bgpBadge(s);
                    const key = `bgp:${s.name}`;
                    const up = s.uiState === 'established' ? formatDuration((s.uptimeSecs ?? 0) + (secondsSince(data?.meta.updatedAt) ?? 0)) : s.downSince ? `down ${shortAge(secondsSince(s.downSince))}` : '—';
                    return (
                      <Fragment key={key}>
                        <tr data-item={key} className={s.disabled ? styles.mutedRow : undefined}>
                          <td><span className={styles.hideMobile}><StateBadge state={b.state} text={b.text} /></span><span className={styles.phoneOnly}><StateBadge state={b.state} text={b.text} iconOnly /></span></td>
                          <td><span className={styles.hideMobile}>{s.name}</span><span className={styles.phoneOnly}><ExpandButton expanded={open.has(key)} onToggle={() => toggle(key)} label={s.name}>{s.name}</ExpandButton></span></td>
                          <td className={`mono ${styles.hideMobile}`}>{s.remoteAddress ?? '—'}</td>
                          <td className={styles.hideMobile}>{s.remoteAs ?? '—'}</td>
                          <td>{up}</td>
                          <td className={`${styles.hideMobile} ${styles.right}`}>{formatCount(s.prefixesReceived)} / {formatCount(s.prefixesSent)}</td>
                        </tr>
                        {open.has(key) && <tr className={`${styles.detailRow} ${styles.phoneOnly}`}><td colSpan={3}><DetailGrid items={[['State', b.text], ['Remote address', s.remoteAddress], ['Remote AS', s.remoteAs], ['Prefixes RX / TX', `${formatCount(s.prefixesReceived)} / ${formatCount(s.prefixesSent)}`]]} /></td></tr>}
                      </Fragment>
                    );
                  })}
                </tbody>
              </table>
            </div>
          </Card>
        )}
        {neighbors.length > 0 && (
          <Card title={`OSPF neighbors (${neighbors.length})`}>
            <div className={styles.tableWrap}>
              <table className={styles.table} aria-label="OSPF neighbors">
                <thead><tr><th className={styles.colNarrow} style={{ width: 150 }}>State</th><th>Router ID</th><th className={styles.hideMobile}>Address</th><th>Interface</th><th className={styles.hideMobile}>Adjacency uptime</th><th className={`${styles.hideMobile} ${styles.right}`}>State changes</th></tr></thead>
                <tbody>
                  {neighbors.map(n => {
                    const b = ospfBadge(n);
                    const key = `ospf:${n.routerId}`;
                    return (
                      <Fragment key={key}>
                        <tr data-item={key}>
                          <td><span className={styles.hideMobile}><StateBadge state={b.state} text={b.text} /></span><span className={styles.phoneOnly}><StateBadge state={b.state} text={b.text} iconOnly /></span></td>
                          <td className="mono"><span className={styles.hideMobile}>{n.routerId}</span><span className={styles.phoneOnly}><ExpandButton expanded={open.has(key)} onToggle={() => toggle(key)} label={n.routerId}>{n.routerId}</ExpandButton></span></td>
                          <td className={`mono ${styles.hideMobile}`}>{n.address ?? '—'}</td>
                          <td>{n.interface ?? '—'}</td>
                          <td className={styles.hideMobile}>{n.lostAt ? `lost ${shortAge(secondsSince(n.lostAt))}` : formatDuration(n.adjacencySecs)}</td>
                          <td className={`${styles.hideMobile} ${styles.right}`}>{formatCount(n.stateChanges)}</td>
                        </tr>
                        {open.has(key) && <tr className={`${styles.detailRow} ${styles.phoneOnly}`}><td colSpan={3}><DetailGrid items={[['Address', n.address], ['Adjacency uptime', n.lostAt ? `lost ${shortAge(secondsSince(n.lostAt))}` : formatDuration(n.adjacencySecs)], ['State changes', formatCount(n.stateChanges)]]} /></td></tr>}
                      </Fragment>
                    );
                  })}
                </tbody>
              </table>
            </div>
          </Card>
        )}
      </div>
    </AreaState>
  );
}
