import { useMemo, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { LineChart, Line, BarChart, Bar, XAxis, YAxis, CartesianGrid, Tooltip, ReferenceLine, ResponsiveContainer } from 'recharts';
import { mdiArrowUpBold } from '@mdi/js';
import { api, type DeviceDto, type DevicePort, type DevicePorts } from '../../../api';
import { Card, FilterChip, StatCard, SearchInput, SkeletonStatRow, SkeletonTable, EmptyState, formatDeviceType } from '../../ui';
import { MdiIcon } from '../../MdiIcon';
import { DetailPanel } from '../../DetailPanel';
import { TimeRangeSelector, useTimeRange, pollIntervalFor } from '../../TimeRangeSelector';
import { useUrlState, useDetailSelection } from '../../../hooks/useUrlState';
import { formatClock } from '../../../utils';
import { areaCopy } from '../areaCopy';
import { AreaState, FreshnessLabel, StateBadge, UsageBar, useHighlight } from '../shared';
import { formatBps, formatCount, formatDateTime, naturalCompare, shortRate, SERIES_COLORS, type UiState } from '../deviceInsights';
import styles from '../device.module.css';

type Filter = 'physical' | 'all' | 'issues' | 'poe' | 'sfp';

const PORT_STATE: Record<DevicePort['state'], { state: UiState; text: string }> = {
  critical: { state: 'critical', text: 'Critical' },
  warning: { state: 'warning', text: 'Warning' },
  normal: { state: 'normal', text: 'Up' },
  no_link: { state: 'info', text: 'No link' },
  disabled: { state: 'disabled', text: 'Disabled' },
};

const STATE_ORDER: Record<DevicePort['state'], number> = { critical: 0, warning: 1, normal: 2, no_link: 3, disabled: 4 };

const TOOLTIP_STYLE = { background: 'var(--chart-tooltip-bg)', border: '1px solid var(--chart-tooltip-border)', borderRadius: 6, fontSize: 12, color: 'var(--chart-tooltip-text)', padding: '4px 8px' };

function linkText(p: DevicePort): { text: string; warn: boolean } {
  if (p.disabled) return { text: 'Disabled', warn: false };
  if (!p.running) return { text: 'No link', warn: false };
  if (!p.rate) return { text: 'Up', warn: false };
  const half = p.fullDuplex === false;
  return { text: `${shortRate(p.rate)} ${half ? 'half' : 'full'}`, warn: half };
}

function poeText(p: DevicePort): string {
  if (!p.poe) return '—';
  const forced = p.poe.mode === 'forced-on' ? ' (forced)' : '';
  if (p.poe.status === 'powered-on' && p.poe.powerW != null) return `${p.poe.powerW.toFixed(1)} W${forced}`;
  return `${p.poe.label}${forced}`;
}

function opticsText(p: DevicePort): string {
  const o = p.optics;
  if (!o) return '—';
  if (!o.present) return 'No module';
  if (!o.ddm || o.rxPowerDbm == null) return 'No diagnostics (DDM)';
  return `${o.rxPowerDbm.toFixed(1)} dBm`;
}

function opticsState(p: DevicePort): UiState | null {
  const o = p.optics;
  if (!o?.present || !o.states || !o.evaluated) return null;
  return o.states.rx === 'info' ? null : o.states.rx;
}

export function PortsTab({ device }: { device: DeviceDto }) {
  const { data, isLoading, error, refetch } = useQuery({
    queryKey: ['device-ports', device.id],
    queryFn: () => api.getDevicePorts(device.id),
    refetchInterval: 30_000,
  });
  const [filter, setFilter] = useUrlState<Filter>('filter', 'physical');
  const [selected] = useUrlState('port');
  const detail = useDetailSelection();
  const [search, setSearch] = useState('');
  const [expanded, setExpanded] = useState(false);

  const ports = useMemo(() => data?.ports ?? [], [data]);
  const counts = useMemo(() => ({
    physical: ports.filter(p => p.physical).length,
    all: ports.length,
    issues: ports.filter(p => p.state === 'warning' || p.state === 'critical').length,
    poe: ports.filter(p => p.hasPoe).length,
    sfp: ports.filter(p => p.hasSfpCage).length,
  }), [ports]);
  const showPoe = counts.poe > 0;
  const showOptics = counts.sfp > 0;

  const rows = useMemo(() => {
    const f = filter ?? 'physical';
    const q = search.trim().toLowerCase();
    return ports
      .filter(p => f === 'all' ? true : f === 'issues' ? p.state === 'warning' || p.state === 'critical' : f === 'poe' ? p.hasPoe : f === 'sfp' ? p.hasSfpCage : p.physical)
      .filter(p => !q || p.name.toLowerCase().includes(q) || (p.comment ?? '').toLowerCase().includes(q))
      .sort((a, b) => STATE_ORDER[a.state] - STATE_ORDER[b.state] || naturalCompare(a.name, b.name));
  }, [ports, filter, search]);

  useHighlight(selected, !!data);
  const selectedPort = selected ? ports.find(p => p.name === selected) : undefined;
  const activeFilter = filter ?? 'physical';

  return (
    <AreaState
      meta={data?.meta}
      copy={areaCopy('ports', formatDeviceType(device.deviceType))}
      loading={isLoading}
      error={error}
      onRetry={() => refetch()}
      skeleton={<><SkeletonStatRow count={4} className={`${styles.portStats} stat-strip`} /><Card><SkeletonTable cols={8} rows={8} /></Card></>}
    >
      <div className={styles.stack}>
        <div className={styles.toolbar}>
          <div className={styles.chips} role="group" aria-label="Filter ports">
            <FilterChip active={activeFilter === 'physical'} onClick={() => setFilter('physical')}>Physical {counts.physical}</FilterChip>
            {counts.issues > 0 && <FilterChip active={activeFilter === 'issues'} onClick={() => setFilter('issues')}>Issues {counts.issues}</FilterChip>}
            {counts.poe > 0 && <FilterChip active={activeFilter === 'poe'} onClick={() => setFilter('poe')}>PoE {counts.poe}</FilterChip>}
            {counts.sfp > 0 && <FilterChip active={activeFilter === 'sfp'} onClick={() => setFilter('sfp')}>SFP {counts.sfp}</FilterChip>}
            <FilterChip active={activeFilter === 'all'} onClick={() => setFilter('all')}>All interfaces {counts.all}</FilterChip>
          </div>
          <span className={styles.toolbarEnd}>
            <SearchInput value={search} onChange={setSearch} placeholder="Search ports…" aria-label="Search ports" />
            <FreshnessLabel updatedAt={data?.meta.updatedAt} intervalSeconds={data?.meta.intervalSeconds ?? 60} deviceOnline={device.status === 'Online'} />
          </span>
        </div>

        {data && <PortStats data={data} />}

        <div className={`${styles.splitLayout} ${expanded && selected ? styles.splitExpanded : ''}`}>
          <div className={styles.splitMain}>
            <Card>
              {rows.length === 0 ? (
                <EmptyState compact icon={<MdiIcon path={areaCopy('ports', '').icon} size={24} />} title="No ports match" />
              ) : (
                <div className={styles.tableWrap}>
                  <table className={styles.table} aria-label="Ports">
                    <thead>
                      <tr>
                        <th style={{ width: 90 }}>State</th>
                        <th>Port</th>
                        <th className={styles.hideMobile}>Link</th>
                        {showPoe && <th className={styles.hideMobile}>PoE</th>}
                        {showOptics && <th className={styles.hideMobile}>Optics (RX)</th>}
                        <th className={`${styles.hideMobile} ${styles.right}`}>Errors (1 h)</th>
                        <th className={`${styles.hideMobile} ${styles.right}`}>Flaps (1 h)</th>
                        <th className={styles.hideMobile} title="RX: received on the port · TX: sent from it (the router's view, so RX on a client port is that client's upload)">Rate RX · TX (avg 60 s)</th>
                        <th className={styles.phoneOnly}>Detail</th>
                      </tr>
                    </thead>
                    <tbody>
                      {rows.map(p => {
                        const st = PORT_STATE[p.state];
                        const link = linkText(p);
                        const os = opticsState(p);
                        const open = () => (selected === p.name ? detail.close({ port: null }) : detail.open({ port: p.name }));
                        return (
                          <tr key={p.name} data-item={p.name} className={`${styles.clickRow} ${selected === p.name ? styles.activeRow : ''} ${p.disabled ? styles.mutedRow : ''}`} onClick={open}>
                            <td>
                              <span className={styles.hideMobile}><StateBadge state={st.state} text={st.text} /></span>
                              <span className={styles.phoneOnly}><StateBadge state={st.state} text={st.text} iconOnly /></span>
                            </td>
                            <td>
                              <button type="button" className={styles.rowButton} onClick={e => { e.stopPropagation(); open(); }} aria-expanded={selected === p.name} title={p.comment ? `${p.name} · ${p.comment}` : p.name}>
                                {p.name}{p.comment && <span className={styles.comment}> · {p.comment}</span>}
                              </button>
                            </td>
                            <td className={`${styles.hideMobile} ${link.warn ? styles.warnText : ''}`}>{link.text}</td>
                            {showPoe && (
                              <td className={styles.hideMobile}>
                                {p.poe ? <span className={styles.nameCell} style={{ fontWeight: 400 }}>
                                  {p.poe.state !== 'info' && <StateBadge state={p.poe.state as UiState} text={poeText(p)} />}
                                  {p.poe.state === 'info' && <span className={styles.muted}>{poeText(p)}</span>}
                                </span> : <span className={styles.muted}>—</span>}
                              </td>
                            )}
                            {showOptics && (
                              <td className={styles.hideMobile}>
                                {os && os !== 'normal' ? <StateBadge state={os} text={opticsText(p)} /> : <span className={p.optics?.present ? undefined : styles.muted}>{opticsText(p)}</span>}
                              </td>
                            )}
                            <td className={`${styles.hideMobile} ${styles.right}`}>
                              {p.physical ? <>
                                {formatCount(p.errorsLastHour)}
                                {p.errorsRising && p.errorsLastHour > 0 && <span className={styles.warnText}> <MdiIcon path={mdiArrowUpBold} size={11} /> rising</span>}
                              </> : '—'}
                            </td>
                            <td className={`${styles.hideMobile} ${styles.right}`}>{p.physical ? formatCount(p.errors.linkDowns.lastHour) : '—'}</td>
                            <td className={styles.hideMobile}>{p.running && p.rxBps != null ? `${formatBps(p.rxBps)} · ${formatBps(p.txBps)}` : '—'}</td>
                            <td className={styles.phoneOnly}>{phoneDetail(p, activeFilter)}</td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                </div>
              )}
            </Card>
          </div>
          {selected && (
            <div className={styles.splitSide}>
              <DetailPanel
                title={selectedPort ? `${selectedPort.name}${selectedPort.comment ? ` · ${selectedPort.comment}` : ''}` : selected}
                expanded={expanded}
                onToggleExpand={() => setExpanded(e => !e)}
                onClose={() => detail.close({ port: null })}
              >
                {selectedPort ? <PortPanel deviceId={device.id} port={selectedPort} /> : <p className={styles.secondary}>Port {selected} isn't on this device anymore.</p>}
              </DetailPanel>
            </div>
          )}
        </div>
      </div>
    </AreaState>
  );
}

function phoneDetail(p: DevicePort, filter: Filter): string {
  if (filter === 'poe') return poeText(p);
  if (filter === 'sfp') return p.optics?.rxPowerDbm != null ? `RX ${p.optics.rxPowerDbm.toFixed(1)} dBm` : opticsText(p);
  if (p.issueTitles.length) return p.issueTitles[0].replace(`${p.name} `, '');
  const link = linkText(p);
  return [link.text, p.poe?.powerW != null ? `${p.poe.powerW.toFixed(1)} W` : null].filter(Boolean).join(' · ');
}

function PortStats({ data }: { data: DevicePorts }) {
  const physical = data.ports.filter(p => p.physical);
  const up = physical.filter(p => p.running && !p.disabled).length;
  const errorPorts = physical.filter(p => p.errorsLastHour > 0).length;
  const optics = data.ports.map(opticsState).filter((s): s is UiState => s === 'warning' || s === 'critical');
  const crit = optics.filter(s => s === 'critical').length;
  const hasSfp = data.ports.some(p => p.hasSfpCage);
  const poe = data.poe;
  return (
    <div className={`${styles.portStats} stat-strip`}>
      <StatCard label="Links up" value={<>{up}<span className={styles.statOf}> / {physical.length}</span></>} />
      {poe.supported && (
        <StatCard
          label="PoE"
          value={poe.budgetW
            ? <UsageBar value={poe.totalW ?? 0} max={poe.budgetW} label="PoE budget used" text={`${(poe.totalW ?? 0).toFixed(1)} W of ${poe.budgetW} W`} />
            : `${(poe.totalW ?? 0).toFixed(1)} W drawn`}
          hint={poe.budgetW ? undefined : 'Budget unknown'}
        />
      )}
      {!poe.supported && poe.meta.status === 'unavailable' && (
        <StatCard label="PoE" value={<span className={styles.muted}>Not available</span>} hint={poe.meta.reason ?? undefined} />
      )}
      <StatCard
        label="Errors (1 h)"
        value={<span className={errorPorts > 0 ? styles.warnText : undefined}>{errorPorts}</span>}
        hint={`port${errorPorts === 1 ? '' : 's'} with errors`}
      />
      {hasSfp && (
        <StatCard
          label="Optics"
          value={<span className={crit ? styles.critText : optics.length ? styles.warnText : undefined}>{crit ? `${crit} critical` : optics.length ? `${optics.length} warning` : 'OK'}</span>}
        />
      )}
    </div>
  );
}

function PortPanel({ deviceId, port: p }: { deviceId: string; port: DevicePort }) {
  const [hours, setHours] = useTimeRange();
  const issues = p.issueTitles;
  const link = linkText(p);
  const o = p.optics;
  const t = o?.thresholds;
  return (
    <div>
      {issues.length > 0 && (
        <div className={styles.panelSection}>
          {issues.map(i => <span key={i} className={p.state === 'critical' ? undefined : styles.warnText}><StateBadge state={p.state === 'critical' ? 'critical' : 'warning'} text={i} /></span>)}
        </div>
      )}
      <div className={styles.panelSection}>
        <span className={styles.sectionTitle}>Link</span>
        <dl className={styles.kv}>
          <dt>Status</dt><dd>{p.disabled ? 'Disabled' : p.running ? `Up${p.rate ? ` · ${p.rate} ${p.fullDuplex === false ? 'half' : 'full'} duplex` : ''}` : 'No link'}</dd>
          {p.running && p.rxBps != null && <><dt>Rate</dt><dd>RX {formatBps(p.rxBps)} · TX {formatBps(p.txBps)} (avg 60 s)</dd></>}
          <dt>Link downs</dt><dd>{p.errors.linkDowns.lastHour} last hour · {p.errors.linkDowns.last24h} last 24 h · {formatCount(p.errors.linkDowns.total)} total</dd>
          {p.lastLinkDown && <><dt>Last down</dt><dd>{p.lastLinkDown}</dd></>}
        </dl>
        {link.warn && <span className={`${styles.small} ${styles.warnText}`}>Half duplex on gigabit gear usually means a negotiation problem.</span>}
      </div>

      {o && (
        <div className={styles.panelSection}>
          <span className={styles.sectionTitle}>Optics</span>
          {!o.present ? <span className={styles.secondary}>No SFP module in this port.</span> : <>
            <span className={styles.secondary}>{[o.vendor, o.partNumber, o.wavelengthNm ? `${o.wavelengthNm} nm` : null, o.serial ? `S/N ${o.serial}` : null].filter(Boolean).join(' · ')}</span>
            {!o.ddm ? <span className={styles.secondary}>This module doesn't report diagnostics (DDM).</span> : <>
              {!o.evaluated && <span className={`${styles.small} ${styles.muted}`}>Link down: optical levels aren't evaluated while the link is down.</span>}
              <div className={styles.tileGrid}>
                <OpticTile label="RX power" value={o.rxPowerDbm != null ? `${o.rxPowerDbm.toFixed(1)} dBm` : '—'} state={o.evaluated ? o.states?.rx : undefined} lowText />
                <OpticTile label="TX power" value={o.txPowerDbm != null ? `${o.txPowerDbm.toFixed(1)} dBm` : '—'} />
                <OpticTile label="Temp" value={o.temperatureC != null ? `${Math.round(o.temperatureC)} °C` : '—'} state={o.evaluated ? o.states?.temp : undefined} />
                <OpticTile label="Voltage" value={o.supplyVoltage != null ? `${o.supplyVoltage.toFixed(2)} V` : '—'} state={o.evaluated ? o.states?.voltage : undefined} />
                <OpticTile label="TX bias" value={o.txBiasMa != null ? `${o.txBiasMa.toFixed(1)} mA` : '—'} />
              </div>
              {t && <span className={`${styles.small} ${styles.muted}`}>Thresholds: RX warn &lt; {t.rxWarn}, crit &lt; {t.rxCrit} dBm ({t.source === 'module' ? 'from module' : 'default'})</span>}
            </>}
          </>}
        </div>
      )}

      <div className={styles.panelSection}>
        <span className={styles.sectionTitle}>Errors</span>
        <table className={styles.miniTable} aria-label={`Error counters of ${p.name}`}>
          <thead><tr><th>Counter</th><th>Last hour</th><th>Last 24 h</th><th>Total</th></tr></thead>
          <tbody>
            {([['RX errors', 'rxErrors'], ['TX errors', 'txErrors'], ['FCS (CRC) errors', 'fcsErrors'], ['RX drops', 'rxDrops'], ['TX drops', 'txDrops']] as const).map(([label, key]) => (
              <tr key={key}><td>{label}</td><td>{formatCount(p.errors[key].lastHour)}</td><td>{formatCount(p.errors[key].last24h)}</td><td>{formatCount(p.errors[key].total)}</td></tr>
            ))}
          </tbody>
        </table>
        {p.errorsRising && p.errorsLastHour > 0 && <span className={`${styles.small} ${styles.warnText}`}><MdiIcon path={mdiArrowUpBold} size={11} /> rising: the latest reading added errors</span>}
        {p.countersResetAt && <span className={`${styles.small} ${styles.muted}`}>Counters reset {formatDateTime(p.countersResetAt)}</span>}
      </div>

      {p.poe && (
        <div className={styles.panelSection}>
          <span className={styles.sectionTitle}>PoE</span>
          <span className={styles.secondary}>
            {[`Setting ${p.poe.mode ?? '—'}`, `Status ${p.poe.label}`, p.poe.voltage != null && `${p.poe.voltage} V`, p.poe.currentMa != null && `${p.poe.currentMa} mA`, p.poe.powerW != null && `${p.poe.powerW} W`].filter(Boolean).join(' · ')}
          </span>
        </div>
      )}

      {p.physical && (
        <div className={styles.panelSection}>
          <div className={styles.toolbar}>
            <span className={styles.sectionTitle}>History</span>
            <span className={styles.toolbarEnd}><TimeRangeSelector value={hours} onChange={setHours} /></span>
          </div>
          <PortCharts deviceId={deviceId} port={p} hours={hours} />
        </div>
      )}
    </div>
  );
}

function OpticTile({ label, value, state, lowText }: { label: string; value: string; state?: string; lowText?: boolean }) {
  const s = (state ?? 'info') as UiState;
  const text = s === 'normal' ? 'Normal' : s === 'warning' ? (lowText ? 'Low' : 'Warning') : s === 'critical' ? (lowText ? 'Very low' : 'Critical') : null;
  return (
    <div className={`${styles.tile} ${s === 'warning' ? styles.tileWarning : s === 'critical' ? styles.tileCritical : ''}`}>
      <span className={styles.tileLabel}>{label}</span>
      <span className={styles.tileValue} style={{ fontSize: 17 }}>{value}</span>
      {text && <StateBadge state={s} text={text} />}
    </div>
  );
}

function PortCharts({ deviceId, port, hours }: { deviceId: string; port: DevicePort; hours: number }) {
  const { data } = useQuery({
    queryKey: ['device-port-history', deviceId, port.name, hours],
    queryFn: () => api.getPortHistory(deviceId, port.name, hours),
    refetchInterval: pollIntervalFor(hours),
    placeholderData: prev => prev,
  });
  const errors = useMemo(() => (data?.errors ?? []).map(([t, rx, tx, fcs]) => ({ t, rx, tx, fcs })), [data]);
  const optics = useMemo(() => {
    if (!data?.rxPowerDbm) return [];
    const tx = new Map(data.txPowerDbm?.map(([t, v]) => [t, v]) ?? []);
    return data.rxPowerDbm.map(([t, v]) => ({ t, rx: v, tx: tx.get(t) }));
  }, [data]);
  const th = port.optics?.thresholds;
  if (!data) return null;
  return (
    <div className={styles.stack}>
      {optics.length > 1 && (
        <div className={styles.chartBox} role="img" aria-label={`Optical power of ${port.name}`}>
          <div className={styles.chartTitle}>Optical power (dBm)</div>
          <ResponsiveContainer width="100%" height={150}>
            <LineChart data={optics} margin={{ left: 4, right: 8, top: 8, bottom: 4 }}>
              <CartesianGrid horizontal vertical={false} stroke="var(--chart-grid)" strokeDasharray="3 3" />
              <XAxis dataKey="t" type="number" scale="time" domain={['dataMin', 'dataMax']} tickFormatter={(t: number) => formatClock(t, hours)} fontSize={10} tick={{ fill: 'var(--chart-axis-tick)' }} axisLine={false} tickLine={false} minTickGap={40} />
              <YAxis width={36} fontSize={10} tick={{ fill: 'var(--chart-axis-tick)' }} axisLine={false} tickLine={false} domain={['auto', 'auto']} />
              <Tooltip contentStyle={TOOLTIP_STYLE} labelFormatter={(t) => formatClock(Number(t), hours)} formatter={(v, n) => [`${Number(v).toFixed(1)} dBm`, n === 'rx' ? 'RX' : 'TX']} isAnimationActive={false} />
              {th && <ReferenceLine y={th.rxWarn} stroke="var(--color-warning)" strokeDasharray="6 4" label={{ value: `warning ${th.rxWarn}`, position: 'insideBottomRight', fill: 'var(--color-warning)', fontSize: 10 }} />}
              {th && <ReferenceLine y={th.rxCrit} stroke="var(--color-error)" strokeDasharray="2 3" label={{ value: `critical ${th.rxCrit}`, position: 'insideBottomRight', fill: 'var(--color-error)', fontSize: 10 }} />}
              <Line dataKey="rx" stroke={SERIES_COLORS[0]} strokeWidth={1.5} dot={false} isAnimationActive={false} />
              <Line dataKey="tx" stroke={SERIES_COLORS[1]} strokeWidth={1.5} dot={false} isAnimationActive={false} />
            </LineChart>
          </ResponsiveContainer>
        </div>
      )}
      {errors.length > 0 ? (
        <div className={styles.chartBox} role="img" aria-label={`Errors per interval of ${port.name}`}>
          <div className={styles.chartTitle}>Errors per {Math.round(data.bucketSeconds / 60)} min</div>
          <ResponsiveContainer width="100%" height={130}>
            <BarChart data={errors} margin={{ left: 4, right: 8, top: 8, bottom: 4 }}>
              <CartesianGrid horizontal vertical={false} stroke="var(--chart-grid)" strokeDasharray="3 3" />
              <XAxis dataKey="t" type="number" scale="time" domain={['dataMin', 'dataMax']} tickFormatter={(t: number) => formatClock(t, hours)} fontSize={10} tick={{ fill: 'var(--chart-axis-tick)' }} axisLine={false} tickLine={false} minTickGap={40} />
              <YAxis width={36} fontSize={10} tick={{ fill: 'var(--chart-axis-tick)' }} axisLine={false} tickLine={false} allowDecimals={false} />
              <Tooltip contentStyle={TOOLTIP_STYLE} labelFormatter={(t) => formatClock(Number(t), hours)} isAnimationActive={false} />
              <Bar dataKey="rx" name="RX" stackId="e" fill={SERIES_COLORS[0]} isAnimationActive={false} />
              <Bar dataKey="tx" name="TX" stackId="e" fill={SERIES_COLORS[1]} isAnimationActive={false} />
              <Bar dataKey="fcs" name="FCS" stackId="e" fill={SERIES_COLORS[2]} isAnimationActive={false} />
            </BarChart>
          </ResponsiveContainer>
        </div>
      ) : <span className={`${styles.small} ${styles.muted}`}>Not enough data for this range yet.</span>}
    </div>
  );
}
