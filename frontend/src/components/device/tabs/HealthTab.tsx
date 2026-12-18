import { useMemo, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { LineChart, Line, XAxis, YAxis, CartesianGrid, Tooltip, ReferenceLine, ResponsiveContainer } from 'recharts';
import { mdiDotsVertical } from '@mdi/js';
import { api, type DeviceDto, type HealthSensor, type HealthHistory } from '../../../api';
import { Button, Card, IconButton, Modal, SkeletonChart, SkeletonStatRow, formatDeviceType } from '../../ui';
import { TimeRangeSelector, useTimeRange, pollIntervalFor } from '../../TimeRangeSelector';
import { useToast } from '../../../hooks/useToast';
import { formatClock } from '../../../utils';
import { areaCopy } from '../areaCopy';
import { AreaState, FreshnessLabel, LiveText, StateBadge, useIsAdmin } from '../shared';
import { formatDateTime, sensorValue, SERIES_COLORS, type UiState } from '../deviceInsights';
import styles from '../device.module.css';
import hs from './HealthTab.module.css';

const GROUPS: { id: HealthSensor['group']; title: string }[] = [
  { id: 'temperature', title: 'Temperature' },
  { id: 'power', title: 'Power' },
  { id: 'fans', title: 'Fans' },
  { id: 'other', title: 'Other' },
];


const TOOLTIP_STYLE = { background: 'var(--chart-tooltip-bg)', border: '1px solid var(--chart-tooltip-border)', borderRadius: 6, fontSize: 12, color: 'var(--chart-tooltip-text)', padding: '4px 8px' };

function tileState(s: HealthSensor, online: boolean): UiState {
  if (!online) return 'unknown';
  if (s.state === 'ignored') return 'info';
  return s.state;
}

function tileText(s: HealthSensor, online: boolean): string {
  if (!online) return 'Unknown';
  if (s.state === 'ignored') return 'Ignored';
  if (s.state === 'info') return s.kind === 'PowerSupply' || s.kind === 'FanState' ? s.text ?? '' : 'Info';
  if (s.kind === 'PowerSupply' || s.kind === 'FanState') return s.state === 'normal' ? 'OK' : 'Failed';
  return s.state === 'normal' ? 'Normal' : s.state === 'warning' ? 'Warning' : 'Critical';
}

export function HealthTab({ device }: { device: DeviceDto }) {
  const isAdmin = useIsAdmin();
  const { data, isLoading, error, refetch } = useQuery({
    queryKey: ['device-health', device.id],
    queryFn: () => api.getDeviceHealth(device.id),
    refetchInterval: 30_000,
  });
  const [hours, setHours] = useTimeRange();
  const [confirm, setConfirm] = useState<HealthSensor | null>(null);
  const toast = useToast();
  const queryClient = useQueryClient();

  const setIgnored = useMutation({
    mutationFn: (keys: string[]) => api.setIgnoredSensors(device.id, keys),
    onSuccess: (_, keys) => {
      const s = confirm;
      if (s) toast.success(keys.includes(s.key) ? `${s.label} ignored` : `${s.label} is monitored again`);
      setConfirm(null);
      for (const k of ['device-health', 'device', 'device-issues', 'devices']) queryClient.invalidateQueries({ queryKey: [k] });
    },
    onError: (e) => toast.error(e instanceof Error ? e.message : 'Couldn\'t update the sensor'),
  });

  const online = data?.deviceOnline ?? device.status === 'Online';
  const sensors = data?.sensors ?? [];
  const ignoredKeys = sensors.filter(s => s.ignored).map(s => s.key);
  const attention = sensors.filter(s => s.state === 'warning' || s.state === 'critical');
  const worst = attention.find(s => s.state === 'critical') ?? attention[0];

  const toggleIgnore = (s: HealthSensor) => {
    if (s.ignored) {
      setConfirm(s);
      setIgnored.mutate(ignoredKeys.filter(k => k !== s.key));
    } else {
      setConfirm(s);
    }
  };

  return (
    <AreaState
      meta={data?.meta}
      copy={areaCopy('health', formatDeviceType(device.deviceType), device.model)}
      loading={isLoading}
      error={error}
      onRetry={() => refetch()}
      skeleton={<><SkeletonStatRow count={4} /><Card title="History"><SkeletonChart height={200} /></Card></>}
    >
      <div className={styles.stack}>
        <div className={styles.toolbar}>
          <span className={hs.statusLine}>
            {!online ? (
              <>Device offline: showing the last readings from {formatDateTime(data?.meta.updatedAt)}.</>
            ) : worst ? (
              <>
                <StateBadge state={worst.state as UiState} />
                {attention.length === 1 ? ` ${worst.label} ${sensorValue(worst.value, worst.text, worst.unit)}` : ` ${attention.length} sensors need attention`}
              </>
            ) : (
              <><StateBadge state="normal" /> {sensors.length} sensors</>
            )}
          </span>
          <span className={styles.toolbarEnd}>
            <FreshnessLabel updatedAt={data?.meta.updatedAt} intervalSeconds={data?.meta.intervalSeconds ?? 60} deviceOnline={online} />
          </span>
        </div>

        {GROUPS.map(g => {
          const list = sensors.filter(s => s.group === g.id);
          if (list.length === 0) return null;
          return (
            <section key={g.id} className={styles.stack} aria-label={g.title}>
              <h2 className={styles.groupTitle}>{g.title}</h2>
              <div className={styles.tileGrid}>
                {list.map(s => {
                  const st = tileState(s, online);
                  return (
                    <div
                      key={s.key}
                      className={`${styles.tile} ${st === 'warning' ? styles.tileWarning : st === 'critical' ? styles.tileCritical : ''} ${!online ? styles.tileDim : ''}`}
                      data-testid={`sensor-${s.key}`}
                      title={s.thresholds ? `Warning at ${s.thresholds.warn} °C, critical at ${s.thresholds.crit} °C` : undefined}
                    >
                      <div className={styles.tileHead}>
                        <span className={styles.tileLabel}>{s.label}</span>
                        {isAdmin && (s.state !== 'info' || s.ignored) && (
                          <IconButton icon={mdiDotsVertical} label={`More actions for ${s.label}`} iconSize={14} className={hs.menuBtn} onClick={() => toggleIgnore(s)} aria-haspopup="dialog" />
                        )}
                      </div>
                      <span className={styles.tileValue}><LiveText text={sensorValue(s.value, s.text, s.unit)} /></span>
                      {s.state !== 'info' || !online ? <StateBadge state={st} text={tileText(s, online)} /> : null}
                      {s.thresholds && <span className={styles.tileHint}>warn {s.thresholds.warn} · crit {s.thresholds.crit}</span>}
                    </div>
                  );
                })}
              </div>
            </section>
          );
        })}

        <HealthHistoryCard deviceId={device.id} hours={hours} setHours={setHours} sensors={sensors} />
        <HealthEvents deviceId={device.id} />
      </div>

      <Modal
        open={confirm !== null && !confirm.ignored}
        onClose={() => setConfirm(null)}
        title={`Ignore ${confirm?.label ?? ''}?`}
        footer={<>
          <Button variant="secondary" onClick={() => setConfirm(null)}>Cancel</Button>
          <Button onClick={() => confirm && setIgnored.mutate([...ignoredKeys, confirm.key])} disabled={setIgnored.isPending}>Ignore sensor</Button>
        </>}
      >
        <p className={hs.confirmText}>
          MikroNet keeps showing {confirm?.label} but won't count it towards the device's health or send alerts for it.
          Use this for sensors of parts that aren't installed, like an empty PSU slot.
        </p>
      </Modal>
    </AreaState>
  );
}

function HealthHistoryCard({ deviceId, hours, setHours, sensors }: { deviceId: string; hours: number; setHours: (h: number) => void; sensors: HealthSensor[] }) {
  const { data, isLoading, error, refetch } = useQuery({
    queryKey: ['device-health-history', deviceId, hours],
    queryFn: () => api.getDeviceHealthHistory(deviceId, hours),
    refetchInterval: pollIntervalFor(hours),
    placeholderData: prev => prev,
  });
  const charts = useMemo(() => buildCharts(data), [data]);
  const cpu = sensors.find(s => s.key === 'cpu-temperature')?.thresholds ?? sensors.find(s => s.thresholds)?.thresholds ?? null;

  return (
    <Card title="History" actions={<TimeRangeSelector value={hours} onChange={setHours} />}>
      {isLoading ? <SkeletonChart height={200} /> : error ? (
        <p className={styles.secondary}>Couldn't load history. <button type="button" className={styles.linkButton} onClick={() => refetch()}>Try again</button></p>
      ) : charts.length === 0 || charts.every(c => c.points.length < 2) ? (
        <p className={styles.secondary}>Not enough data for this range yet.</p>
      ) : (
        <div className={styles.chartGrid}>
          {charts.map(c => <SeriesChart key={c.id} chart={c} hours={hours} thresholds={c.id === 'temperature' ? cpu : null} />)}
        </div>
      )}
    </Card>
  );
}

interface ChartDef {
  id: string;
  title: string;
  unit: string;
  series: { key: string; label: string }[];
  points: Record<string, number>[];
}

function buildCharts(h: HealthHistory | undefined): ChartDef[] {
  if (!h) return [];
  const defs: { id: string; title: string; unit: string; match: (s: HealthHistory['series'][number]) => boolean }[] = [
    { id: 'temperature', title: 'Temperature (°C)', unit: '°C', match: s => s.unit === 'C' },
    { id: 'voltage', title: 'Voltage (V)', unit: 'V', match: s => s.unit === 'V' },
    { id: 'fans', title: 'Fans (rpm)', unit: 'rpm', match: s => s.unit === 'RPM' },
    { id: 'power', title: 'Power (W)', unit: 'W', match: s => s.unit === 'W' },
  ];
  return defs.flatMap(d => {
    const series = h.series.filter(d.match);
    if (series.length === 0) return [];
    const byT = new Map<number, Record<string, number>>();
    for (const s of series) {
      for (const [t, avg] of s.points) {
        const row = byT.get(t) ?? { t };
        row[s.key] = avg;
        byT.set(t, row);
      }
    }
    return [{ id: d.id, title: d.title, unit: d.unit, series: series.map(s => ({ key: s.key, label: s.label })), points: [...byT.values()].sort((a, b) => a.t - b.t) }];
  });
}

/**
 * Y axis for a sensor chart. A nearly flat series (a steady 24.1 V) gets a minimum range around it, so
 * the ticks are far enough apart to read differently at the precision shown.
 */
function sensorYAxis(chart: ChartDef): { domain: [number, number] | ['auto', 'auto']; decimals: number } {
  const values = chart.points.flatMap(p => chart.series.map(s => p[s.key])).filter((v): v is number => typeof v === 'number');
  if (values.length === 0) return { domain: ['auto', 'auto'], decimals: 0 };
  const min = Math.min(...values);
  const max = Math.max(...values);
  const minSpan = Math.max(Math.abs((min + max) / 2) * 0.04, 1);
  const span = Math.max(max - min, minSpan);
  const decimals = span < 5 ? 1 : 0;
  if (max - min >= minSpan) return { domain: ['auto', 'auto'], decimals };
  const pad = (minSpan - (max - min)) / 2;
  return { domain: [min - pad, max + pad], decimals };
}

function SeriesChart({ chart, hours, thresholds }: { chart: ChartDef; hours: number; thresholds: { warn: number; crit: number } | null }) {
  const [hidden, setHidden] = useState<Set<string>>(new Set());
  const yAxis = useMemo(() => sensorYAxis(chart), [chart]);
  const summary = `${chart.title}: ${chart.series.map(s => s.label).join(', ')}${thresholds ? `, warning at ${thresholds.warn}, critical at ${thresholds.crit}` : ''}`;
  return (
    <div className={styles.chartBox}>
      <div className={styles.chartTitle}>{chart.title}</div>
      <div role="img" aria-label={summary}>
        <ResponsiveContainer width="100%" height={180}>
          <LineChart data={chart.points} margin={{ left: 4, right: 8, top: 8, bottom: 4 }}>
            <CartesianGrid horizontal vertical={false} stroke="var(--chart-grid)" strokeDasharray="3 3" />
            <XAxis dataKey="t" type="number" scale="time" domain={['dataMin', 'dataMax']} tickFormatter={(t: number) => formatClock(t, hours)} fontSize={10} tick={{ fill: 'var(--chart-axis-tick)' }} axisLine={false} tickLine={false} minTickGap={40} />
            <YAxis width={40} fontSize={10} tick={{ fill: 'var(--chart-axis-tick)' }} axisLine={false} tickLine={false} domain={yAxis.domain} tickCount={5} tickFormatter={(v: number) => v.toFixed(yAxis.decimals)} />
            <Tooltip contentStyle={TOOLTIP_STYLE} labelFormatter={(t) => formatClock(Number(t), hours)} formatter={(v, name) => [`${Number(v).toFixed(1)} ${chart.unit}`, chart.series.find(s => s.key === name)?.label ?? String(name)]} isAnimationActive={false} />
            {thresholds && <ReferenceLine y={thresholds.crit} stroke="var(--color-error)" strokeDasharray="2 3" label={{ value: `critical ${thresholds.crit} (CPU)`, position: 'insideTopRight', fill: 'var(--color-error)', fontSize: 10 }} />}
            {thresholds && <ReferenceLine y={thresholds.warn} stroke="var(--color-warning)" strokeDasharray="6 4" label={{ value: `warning ${thresholds.warn} (CPU)`, position: 'insideTopRight', fill: 'var(--color-warning)', fontSize: 10 }} />}
            {chart.series.map((s, i) => !hidden.has(s.key) && (
              <Line key={s.key} type="monotone" dataKey={s.key} stroke={SERIES_COLORS[i % SERIES_COLORS.length]} strokeWidth={1.5} dot={false} isAnimationActive={false} connectNulls />
            ))}
          </LineChart>
        </ResponsiveContainer>
      </div>
      {chart.series.length > 1 && (
        <div className={styles.legend}>
          {chart.series.map((s, i) => (
            <button
              key={s.key}
              type="button"
              className={styles.legendButton}
              aria-pressed={!hidden.has(s.key)}
              onClick={() => setHidden(prev => { const n = new Set(prev); if (n.has(s.key)) n.delete(s.key); else n.add(s.key); return n; })}
            >
              <span className={styles.legendSwatch} style={{ background: SERIES_COLORS[i % SERIES_COLORS.length] }} />
              {s.label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

function HealthEvents({ deviceId }: { deviceId: string }) {
  const { data } = useQuery({ queryKey: ['device-events', deviceId, 'hardware'], queryFn: () => api.getDeviceEvents(deviceId, 'hardware', 20), refetchInterval: 60_000 });
  return (
    <Card title="Recent health events">
      {!data || data.length === 0 ? <p className={styles.secondary}>No health events yet.</p> : (
        <div className={styles.list}>
          {data.map((e, i) => (
            <div key={`${e.at}-${i}`} className={styles.listRow}>
              <StateBadge state={(e.to === 'warning' || e.to === 'critical' ? e.to : 'normal') as UiState} iconOnly />
              <span className={styles.listMain}>
                <span className={styles.listTitle}>{e.message}</span>
                <span className={`${styles.listMeta} ${styles.phoneOnly}`}>{e.to === 'critical' ? 'Critical' : e.to === 'warning' ? 'Warning' : 'Recovered'} · {formatDateTime(e.at)}</span>
              </span>
              <span className={`${styles.listEnd} ${styles.hideMobile}`}>{e.to === 'critical' ? 'Critical' : e.to === 'warning' ? 'Warning' : 'Recovered'} · {formatDateTime(e.at)}</span>
            </div>
          ))}
        </div>
      )}
    </Card>
  );
}
