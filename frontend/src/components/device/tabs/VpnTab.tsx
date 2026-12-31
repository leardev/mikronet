import { Fragment, useMemo, useState } from 'react';
import { useQuery, keepPreviousData } from '@tanstack/react-query';
import { api, type DeviceDto, type WireGuardPeerDto, type IpsecPeerDto, type AreaMeta } from '../../../api';
import { Card, FilterChip, SearchInput, Pagination, SkeletonTable, EmptyState, formatDeviceType } from '../../ui';
import { MdiIcon } from '../../MdiIcon';
import { useUrlState } from '../../../hooks/useUrlState';
import { formatBytes, formatDuration } from '../../../utils';
import { areaCopy } from '../areaCopy';
import { AreaState, DetailGrid, ExpandButton, FreshnessLabel, StateBadge, useExpanded, useHighlight, useTick } from '../shared';
import { secondsSince, shortAge, type UiState } from '../deviceInsights';
import styles from '../device.module.css';

const WG_STATE: Record<WireGuardPeerDto['state'], { state: UiState; text: string }> = {
  up: { state: 'normal', text: 'Up' },
  down: { state: 'critical', text: 'Down' },
  idle: { state: 'info', text: 'Idle' },
  never: { state: 'info', text: 'Never' },
  disabled: { state: 'disabled', text: 'Disabled' },
};

const IPSEC_STATE: Record<IpsecPeerDto['uiState'], UiState> = { established: 'normal', not_connected: 'critical', waiting: 'info', other: 'warning' };

const bytes = (n: number | null) => (n == null ? '—' : formatBytes(n));

/** Seconds since the last handshake, ticking client-side from the reading time. */
function handshakeAge(p: WireGuardPeerDto, updatedAt: string | null): number | null {
  if (p.lastHandshakeSecs == null) return null;
  return p.lastHandshakeSecs + Math.max(0, secondsSince(updatedAt) ?? 0);
}

export function VpnTab({ device }: { device: DeviceDto }) {
  const [page, setPage] = useState(1);
  const [pppQ, setPppQ] = useState('');
  const { data, isLoading, error, refetch } = useQuery({
    queryKey: ['device-vpn', device.id, page, pppQ],
    queryFn: () => api.getDeviceVpn(device.id, page, pppQ),
    refetchInterval: 30_000,
    placeholderData: keepPreviousData,
  });
  const [peer] = useUrlState('peer');
  useHighlight(peer, !!data);
  useTick(10_000);

  const wg = data?.wireguard.peers ?? [];
  const ipsec = data?.ipsec.peers ?? [];
  const summary = [
    wg.length > 0 && `WireGuard ${wg.filter(p => p.state === 'up').length} of ${wg.length} up`,
    ipsec.length > 0 && `IPsec ${ipsec.filter(p => p.uiState === 'established').length} of ${ipsec.length} established`,
    (data?.ppp.total ?? 0) > 0 && `${data?.ppp.total} PPP sessions`,
  ].filter(Boolean).join(' · ');

  return (
    <AreaState meta={data?.meta} copy={areaCopy('vpn', formatDeviceType(device.deviceType))} loading={isLoading} error={error} onRetry={() => refetch()} skeleton={<Card><SkeletonTable cols={8} /></Card>}>
      <div className={styles.stack}>
        <div className={styles.toolbar}>
          <span className={styles.secondary}>{summary}</span>
          <span className={styles.toolbarEnd}>
            <FreshnessLabel updatedAt={data?.meta.updatedAt} intervalSeconds={data?.meta.intervalSeconds ?? 30} deviceOnline={device.status === 'Online'} />
          </span>
        </div>
        {data && <WireGuardCard meta={data.wireguard.meta} peers={wg} updatedAt={data.wireguard.meta.updatedAt} />}
        {data && <IpsecCard meta={data.ipsec.meta} peers={ipsec} />}
        {data && (data.ppp.total > 0 || pppQ || data.ppp.meta.status === 'unavailable') && (
          <Card title={`PPP sessions (${data.ppp.total})`} actions={<SearchInput value={pppQ} onChange={v => { setPppQ(v); setPage(1); }} placeholder="Search name, caller ID, address…" aria-label="Search PPP sessions" />}>
            {data.ppp.meta.status === 'unavailable' ? <SubUnavailable name="PPP" meta={data.ppp.meta} /> : data.ppp.sessions.length === 0 ? (
              <p className={styles.secondary}>No sessions match</p>
            ) : <>
              <div className={styles.tableWrap}>
                <table className={styles.table} aria-label="PPP sessions">
                  <thead><tr><th>Name</th><th>Service</th><th className={styles.hideMobile}>Caller ID</th><th className={styles.hideMobile}>Address</th><th>Uptime</th></tr></thead>
                  <tbody>
                    {data.ppp.sessions.map(s => (
                      <tr key={s.name}>
                        <td title={s.name}>{s.name}</td>
                        <td>{s.service ?? '—'}</td>
                        <td className={`mono ${styles.hideMobile}`}>{s.callerId ?? '—'}</td>
                        <td className={`mono ${styles.hideMobile}`}>{s.address ?? '—'}</td>
                        <td>{formatDuration(s.uptimeSecs)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
              <Pagination page={data.ppp.page} totalPages={Math.ceil(data.ppp.total / data.ppp.pageSize)} onChange={setPage} summary={`${data.ppp.total} sessions`} />
            </>}
          </Card>
        )}
      </div>
    </AreaState>
  );
}

function SubUnavailable({ name, meta }: { name: string; meta: AreaMeta }) {
  return (
    <EmptyState compact icon={<MdiIcon path={areaCopy('vpn', '').icon} size={20} />} title={`${name} isn't available`} description={<>
      {meta.reason && <code className={styles.reason}>{meta.reason}</code>}
      <span className={styles.reasonHint}>The menu may be missing on this RouterOS version, or the API user may not read it.</span>
    </>} />
  );
}

function WireGuardCard({ meta, peers, updatedAt }: { meta: AreaMeta; peers: WireGuardPeerDto[]; updatedAt: string | null }) {
  const [downOnly, setDownOnly] = useState(false);
  const [q, setQ] = useState('');
  const [open, toggle] = useExpanded();
  const rows = useMemo(() => peers
    .filter(p => !downOnly || p.state === 'down')
    .filter(p => !q || [p.name, p.interface ?? '', p.endpoint ?? '', ...p.allowedAddress].some(v => v.toLowerCase().includes(q.toLowerCase()))), [peers, downOnly, q]);
  if (meta.status === 'unavailable') return <Card title="WireGuard peers"><SubUnavailable name="WireGuard" meta={meta} /></Card>;
  if (peers.length === 0) return null;
  const hasDown = peers.some(p => p.state === 'down');
  return (
    <Card title={`WireGuard peers (${peers.length})`} actions={<>
      {hasDown && <FilterChip active={downOnly} onClick={() => setDownOnly(v => !v)}>Down only</FilterChip>}
      <span className={styles.hideMobile}><SearchInput value={q} onChange={setQ} placeholder="Search peers…" aria-label="Search WireGuard peers" /></span>
    </>}>
      {rows.length === 0 ? <p className={styles.secondary}>No peers match</p> : (
        <div className={styles.tableWrap}>
          <table className={styles.table} aria-label="WireGuard peers">
            <thead>
              <tr>
                <th className={styles.colNarrow} style={{ width: 96 }}>State</th><th>Peer</th><th className={styles.hideMobile}>Interface</th><th className={styles.hideMobile}>Endpoint</th>
                <th className={styles.hideMobile}>Allowed address</th><th>Last handshake</th><th className={`${styles.hideMobile} ${styles.right}`} title="Received on this interface, as the router counts it">RX</th><th className={`${styles.hideMobile} ${styles.right}`} title="Sent from this interface, as the router counts it">TX</th>
              </tr>
            </thead>
            <tbody>
              {rows.map(p => {
                const s = WG_STATE[p.state];
                const age = handshakeAge(p, updatedAt);
                const title = p.state === 'idle' || p.state === 'never' ? 'No endpoint configured: this peer connects only when its client does, so MikroNet doesn\'t alert.' : undefined;
                return (
                  <Fragment key={p.id}>
                    <tr data-item={p.id} className={p.disabled ? styles.mutedRow : undefined}>
                      <td><span className={styles.hideMobile}><StateBadge state={s.state} text={s.text} title={title} /></span><span className={styles.phoneOnly}><StateBadge state={s.state} text={s.text} title={title} iconOnly /></span></td>
                      <td>
                        <span className={styles.hideMobile} title={p.name}>{p.name}</span>
                        <span className={styles.phoneOnly}><ExpandButton expanded={open.has(p.id)} onToggle={() => toggle(p.id)} label={p.name}>{p.name}</ExpandButton></span>
                      </td>
                      <td className={styles.hideMobile}>{p.interface ?? '—'}</td>
                      <td className={`mono ${styles.hideMobile}`}>{p.endpointConfigured || p.endpoint ? p.endpoint ?? '—' : <span className={styles.muted}>(roaming)</span>}</td>
                      <td className={`mono ${styles.hideMobile}`} title={p.allowedAddress.join(', ')}>{p.allowedAddress.join(', ') || '—'}</td>
                      <td>{age == null ? 'never' : `${shortAge(age)} ago`}</td>
                      <td className={`${styles.hideMobile} ${styles.right}`}>{bytes(p.rxBytes)}</td>
                      <td className={`${styles.hideMobile} ${styles.right}`}>{bytes(p.txBytes)}</td>
                    </tr>
                    {open.has(p.id) && (
                      <tr className={`${styles.detailRow} ${styles.phoneOnly}`}>
                        <td colSpan={3}>
                          <DetailGrid items={[['Interface', p.interface], ['Endpoint', p.endpoint ?? '(roaming)'], ['Allowed address', p.allowedAddress.join(', ')], ['RX · TX', `${bytes(p.rxBytes)} · ${bytes(p.txBytes)}`]]} />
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
  );
}

function IpsecCard({ meta, peers }: { meta: AreaMeta; peers: IpsecPeerDto[] }) {
  const [open, toggle] = useExpanded();
  if (meta.status === 'unavailable') return <Card title="IPsec peers"><SubUnavailable name="IPsec" meta={meta} /></Card>;
  if (peers.length === 0) return null;
  const text = (p: IpsecPeerDto) => p.uiState === 'established' ? 'Established' : p.uiState === 'not_connected' ? 'Not connected' : p.uiState === 'waiting' ? 'Waiting' : (p.state ?? 'Unknown');
  const uptime = (p: IpsecPeerDto) => p.uptimeSecs != null ? formatDuration(p.uptimeSecs) : p.downSince ? `down ${shortAge(secondsSince(p.downSince))}` : '—';
  return (
    <Card title={`IPsec peers (${peers.length})`}>
      <div className={styles.tableWrap}>
        <table className={styles.table} aria-label="IPsec peers">
          <thead><tr><th className={styles.colNarrow} style={{ width: 130 }}>State</th><th>Peer</th><th className={styles.hideMobile}>Remote address</th><th className={styles.hideMobile}>Local address</th><th>Uptime</th><th className={`${styles.hideMobile} ${styles.right}`} title="Received on this interface, as the router counts it">RX</th><th className={`${styles.hideMobile} ${styles.right}`} title="Sent from this interface, as the router counts it">TX</th></tr></thead>
          <tbody>
            {peers.map(p => (
              <Fragment key={p.id}>
                <tr data-item={p.id}>
                  <td>
                    <span className={styles.hideMobile}><StateBadge state={IPSEC_STATE[p.uiState]} text={text(p)} title={p.uiState === 'waiting' ? 'Passive peer: waits for the other side to connect.' : undefined} /></span>
                    <span className={styles.phoneOnly}><StateBadge state={IPSEC_STATE[p.uiState]} text={text(p)} iconOnly /></span>
                  </td>
                  <td>
                    <span className={styles.hideMobile}>{p.name}</span>
                    <span className={styles.phoneOnly}><ExpandButton expanded={open.has(p.id)} onToggle={() => toggle(p.id)} label={p.name}>{p.name}</ExpandButton></span>
                  </td>
                  <td className={`mono ${styles.hideMobile}`}>{p.remoteAddress ?? '—'}</td>
                  <td className={`mono ${styles.hideMobile}`}>{p.localAddress ?? '—'}</td>
                  <td>{uptime(p)}</td>
                  <td className={`${styles.hideMobile} ${styles.right}`}>{bytes(p.rxBytes)}</td>
                  <td className={`${styles.hideMobile} ${styles.right}`}>{bytes(p.txBytes)}</td>
                </tr>
                {open.has(p.id) && (
                  <tr className={`${styles.detailRow} ${styles.phoneOnly}`}>
                    <td colSpan={3}><DetailGrid items={[['State', text(p)], ['Remote address', p.remoteAddress], ['Local address', p.localAddress], ['RX · TX', `${bytes(p.rxBytes)} · ${bytes(p.txBytes)}`]]} /></td>
                  </tr>
                )}
              </Fragment>
            ))}
          </tbody>
        </table>
      </div>
    </Card>
  );
}
