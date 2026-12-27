import { useEffect, useMemo, useState } from 'react';
import type { ReactNode } from 'react';
import {
  ResponsiveContainer,
  LineChart,
  Line,
  BarChart,
  Bar,
  XAxis,
  YAxis,
  CartesianGrid,
  Tooltip,
} from 'recharts';
import {
  mdiChevronDown,
  mdiChevronRight,
  mdiAlertOctagon,
  mdiAlert,
  mdiInformationOutline,
  mdiShieldCheckOutline,
  mdiFlagOffOutline,
  mdiRouter,
  mdiHistory,
} from '@mdi/js';
import { Link } from 'react-router';
import { MOBILE_QUERY } from '../../hooks/useIsMobile';
import type { ActiveConnectionDto } from '../../api';
import { MdiIcon } from '../MdiIcon';
import { SegmentedControl, LiveNumber } from '../ui';
import { useLiveWindow } from '../../hooks/useLive';
import { AppIcon, AsnIcon } from '../AppIcons';
import { ClientIcon } from '../ClientIcon';
import { formatBytes, formatBitsPerSec, formatClock, DOWNLOAD_COLOR, UPLOAD_COLOR } from '../../utils';
import {
  clientKey,
  clientLabel,
  composition,
  groupBy,
  metricValue,
  topBy,
  type BreakdownItem,
  type CompositionRow,
  type Detection,
  type DetectionSeverity,
  type HistorySample,
  type InsightMetric,
} from './connectionAnalysis';
import styles from './ConnectionInsights.module.css';

/**
 * Validated (dataviz validate_palette.js) against #1c1e21 and #ffffff: passes CVD separation in
 * both themes. The table's purple upload text is not reused here because blue/purple collapse
 * under deuteranopia once they are the only thing telling two lines apart.
 */
const SERIES_DOWNLOAD = DOWNLOAD_COLOR;
const SERIES_UPLOAD = UPLOAD_COLOR;

const COLLAPSE_STORAGE_KEY = 'connections-insights-collapsed-v1';
const METRIC_STORAGE_KEY = 'connections-insights-metric-v1';
const TOP_N = 6;

const METRICS: { id: InsightMetric; label: string }[] = [
  { id: 'rate', label: 'Rate' },
  { id: 'volume', label: 'Volume' },
  { id: 'connections', label: 'Conns' },
];

/** A stored yes/no; `fallback` when nothing was stored yet. */
function loadBool(key: string, fallback: boolean): boolean {
  try {
    const raw = localStorage.getItem(key);
    return raw === null ? fallback : raw === '1';
  } catch { return fallback; }
}

function loadMetric(): InsightMetric {
  try {
    const raw = localStorage.getItem(METRIC_STORAGE_KEY);
    if (raw === 'rate' || raw === 'volume' || raw === 'connections') return raw;
  } catch { /* ignore */ }
  return 'rate';
}

function formatMetric(value: number, metric: InsightMetric): string {
  switch (metric) {
    case 'rate': return value > 0 ? formatBitsPerSec(value) : '—';
    case 'volume': return formatBytes(value);
    case 'connections': return value.toLocaleString();
  }
}

export interface ConnectionInsightsProps {
  rows: readonly ActiveConnectionDto[];
  history: readonly HistorySample[];
  detections: readonly Detection[];
  newFlowCount: number;
  /** What the trend charts cover — they follow only the client filter, never the table filters. */
  trendScope: string;
  selected: {
    applications: ReadonlySet<string>;
    clients: ReadonlySet<string>;
    countries: ReadonlySet<string>;
    asns: ReadonlySet<string>;
  };
  onToggleApplication: (app: string) => void;
  onToggleClient: (key: string) => void;
  onToggleCountry: (code: string) => void;
  onToggleAsn: (asn: string) => void;
  onSelectDetection: (d: Detection) => void;
  /** Shown on its own tab: no collapse toggle */
  alwaysOpen?: boolean;
}

export function ConnectionInsights(props: ConnectionInsightsProps) {
  const { rows, history, detections, newFlowCount } = props;
  // Collapsed by default on phones, where the charts would push the connection list far down
  const [storedCollapsed, setCollapsed] = useState(() => loadBool(COLLAPSE_STORAGE_KEY, window.matchMedia(MOBILE_QUERY).matches));
  const collapsed = !props.alwaysOpen && storedCollapsed;
  const [metric, setMetric] = useState<InsightMetric>(loadMetric);

  useEffect(() => {
    try { localStorage.setItem(COLLAPSE_STORAGE_KEY, storedCollapsed ? '1' : '0'); } catch { /* ignore */ }
  }, [storedCollapsed]);
  useEffect(() => {
    try { localStorage.setItem(METRIC_STORAGE_KEY, metric); } catch { /* ignore */ }
  }, [metric]);

  const open = useMemo(() => rows.filter(c => c.isOpen), [rows]);

  const severityCounts = useMemo(() => {
    const counts: Record<DetectionSeverity, number> = { critical: 0, warning: 0, info: 0 };
    for (const d of detections) counts[d.severity]++;
    return counts;
  }, [detections]);

  return (
    <section className={styles.insights} aria-label="Connection insights">
      <div className={styles.header}>
        {props.alwaysOpen ? (
          <span className={styles.headerTitle}>Insights</span>
        ) : (
          <button
            type="button"
            className={styles.collapseBtn}
            onClick={() => setCollapsed(c => !c)}
            aria-expanded={!collapsed}
          >
            <MdiIcon path={collapsed ? mdiChevronRight : mdiChevronDown} size={16} />
            <span className={styles.headerTitle}>Insights</span>
          </button>
        )}
        <div className={styles.headerSummary}>
          {severityCounts.critical > 0 && <SeverityPill severity="critical" count={severityCounts.critical} />}
          {severityCounts.warning > 0 && <SeverityPill severity="warning" count={severityCounts.warning} />}
          {severityCounts.info > 0 && <SeverityPill severity="info" count={severityCounts.info} />}
          {detections.length === 0 && (
            <span className={styles.allClear}>
              <MdiIcon path={mdiShieldCheckOutline} size={13} /> No detections
            </span>
          )}
          <span className={styles.newFlows} title="Pairs of client and remote host that appeared in the last minute">
            {newFlowCount.toLocaleString()} new / min
          </span>
          <span className={styles.newFlows} title="Trends follow the client filter only; the cards below follow every table filter">
            · Trends: {props.trendScope}
          </span>
        </div>
        {!collapsed && (
          <SegmentedControl
            aria-label="Rank breakdowns by"
            value={metric}
            onChange={setMetric}
            options={METRICS.map(m => ({ value: m.id, label: m.label }))}
          />
        )}
      </div>

      {!collapsed && (
        <div className={styles.body}>
          <LiveTrends history={history} />

          <div className={styles.midGrid}>
            <DetectionsCard detections={detections} onSelect={props.onSelectDetection} />
            <CompositionCard rows={open} />
          </div>

          <div className={styles.breakdownGrid}>
            <BreakdownCard
              title="Applications"
              items={groupBy(open, c => c.application, c => c.application)}
              metric={metric}
              selected={props.selected.applications}
              onToggle={props.onToggleApplication}
              icon={item => <AppIcon name={item.key} size={14} />}
            />
            <BreakdownCard
              title="Clients"
              items={groupBy(open, clientKey, clientLabel, c => (c.clientName ? c.clientIp : undefined))}
              metric={metric}
              selected={props.selected.clients}
              onToggle={props.onToggleClient}
              icon={item => <ClientIcon mac={item.sample.clientMac} ip={item.sample.clientIp} hostname={item.sample.clientName} icon={item.sample.clientIcon} router={item.sample.isRouterOriginated} size={14} />}
            />
            <BreakdownCard
              title="Countries"
              items={groupBy(open, c => (c.isRouterOriginated ? null : c.countryCode), c => c.countryName ?? c.countryCode ?? '')}
              metric={metric}
              selected={props.selected.countries}
              onToggle={props.onToggleCountry}
              icon={item => <Flag code={item.key} />}
              emptyText="No remote hosts with a known country"
            />
            <BreakdownCard
              title="Networks"
              items={groupBy(open, c => c.asName, c => c.asName ?? '')}
              metric={metric}
              selected={props.selected.asns}
              onToggle={props.onToggleAsn}
              icon={item => <AsnIcon asName={item.key} asDomain={item.sample.asDomain} size={14} />}
              emptyText="No ASN data for these flows"
            />
          </div>
        </div>
      )}
    </section>
  );
}

// ── Header bits ──

const SEVERITY_META: Record<DetectionSeverity, { icon: string; label: string; className: string }> = {
  critical: { icon: mdiAlertOctagon, label: 'critical', className: styles.sevCritical },
  warning: { icon: mdiAlert, label: 'warning', className: styles.sevWarning },
  info: { icon: mdiInformationOutline, label: 'info', className: styles.sevInfo },
};

function SeverityPill({ severity, count }: { severity: DetectionSeverity; count: number }) {
  const meta = SEVERITY_META[severity];
  return (
    <span className={`${styles.pill} ${meta.className}`}>
      <MdiIcon path={meta.icon} size={12} />
      {count} {meta.label}
    </span>
  );
}

function Flag({ code }: { code: string }) {
  if (!code) return <MdiIcon path={mdiFlagOffOutline} size={14} />;
  return (
    <img
      className={styles.flag}
      src={`https://flagcdn.com/w20/${code.toLowerCase()}.png`}
      alt=""
      width={16}
      height={11}
      loading="lazy"
    />
  );
}

// ── Trend charts ──

const AXIS_TICK = { fill: 'var(--chart-axis-tick)', fontSize: 10 };

/** The trends show up to the last 5 minutes of the page's own 5 s samples… */
const TREND_WINDOW_MS = 5 * 60_000;
/** …and never less than a minute, so the first samples after opening the page are not a sliver at the edge. */
const TREND_MIN_WINDOW_MS = 60_000;
/** One poll plus slack behind now, so the newest sample has arrived before the edge reaches it. */
const TREND_LAG_MS = 6_000;

type TimeDomain = [number, number];

/**
 * The three trend charts on one continuously sliding time axis: they scroll smoothly between
 * polls instead of shifting a whole step left every 5 s. The history only starts when the page
 * opens, so the window grows with it — from one minute up to five — instead of showing five
 * mostly empty minutes. Kept in its own component so the window's ticks only re-render the charts.
 */
function LiveTrends({ history }: { history: readonly HistorySample[] }) {
  const [, end] = useLiveWindow(TREND_WINDOW_MS, TREND_LAG_MS);
  const first = history[0]?.t ?? end;
  const domain: TimeDomain = [Math.max(end - TREND_WINDOW_MS, Math.min(first, end - TREND_MIN_WINDOW_MS)), end];
  const last = history.at(-1);
  return (
    <div className={styles.trendGrid}>
      <ThroughputTrend history={history} domain={domain} />
      <CountTrend
        history={history}
        domain={domain}
        title="Open connections"
        dataKey="connections"
        current={last?.connections}
        note={last ? `${last.flows.toLocaleString()} flows` : undefined}
      />
      <NewFlowsTrend history={history} domain={domain} />
    </div>
  );
}

/**
 * Bar width for one 5 s sample on a ~300 px trend chart: wide while the window is short, thin at
 * five minutes. Rounded to whole pixels so it only changes in visible steps as the window grows.
 */
function barSizeFor([start, end]: TimeDomain): number {
  const slots = Math.max(1, (end - start) / 5_000);
  return Math.min(10, Math.max(2, Math.round(300 / slots * 0.6)));
}

function TimeAxis({ domain }: { domain: TimeDomain }) {
  return <XAxis dataKey="t" type="number" scale="time" domain={domain} allowDataOverflow hide />;
}

interface TooltipPayload {
  dataKey?: string | number;
  value?: number;
  color?: string;
  payload?: HistorySample;
}

function TrendTooltip({ active, payload, rows }: {
  active?: boolean;
  payload?: TooltipPayload[];
  rows: { key: keyof HistorySample; label: string; color?: string; format: (v: number) => string }[];
}) {
  const sample = payload?.[0]?.payload;
  if (!active || !sample) return null;
  return (
    <div className={styles.tooltip}>
      <div className={styles.tooltipTime}>{formatClock(sample.t)}</div>
      {rows.map(r => (
        <div key={r.key} className={styles.tooltipRow}>
          {r.color && <span className={styles.tooltipSwatch} style={{ background: r.color }} />}
          <span className={styles.tooltipName}>{r.label}</span>
          <span className={styles.tooltipValue}>{r.format(sample[r.key])}</span>
        </div>
      ))}
    </div>
  );
}

function TrendCard({ title, value, note, legend, children, ready }: {
  title: string;
  value: ReactNode;
  note?: ReactNode;
  legend?: ReactNode;
  children: ReactNode;
  ready: boolean;
}) {
  return (
    <div className={styles.card}>
      <div className={styles.trendHead}>
        <span className={styles.cardTitle}>{title}</span>
        {legend}
      </div>
      <div className={styles.trendValue}>
        {value}
        {note && <span className={styles.trendNote}>{note}</span>}
      </div>
      <div className={styles.trendChart}>
        {ready ? children : <div className={styles.trendEmpty}>Collecting samples… the first points appear within ~10 s</div>}
      </div>
    </div>
  );
}

function ThroughputTrend({ history, domain }: { history: readonly HistorySample[]; domain: TimeDomain }) {
  const last = history.at(-1);
  return (
    <TrendCard
      title="Throughput"
      ready={history.length >= 2}
      value={
        <span className={styles.dualValue}>
          <span><span className={styles.arrow}>↓</span><LiveNumber value={last?.rx ?? 0} format={formatBitsPerSec} /></span>
          <span><span className={styles.arrow}>↑</span><LiveNumber value={last?.tx ?? 0} format={formatBitsPerSec} /></span>
        </span>
      }
      legend={
        <span className={styles.legend}>
          <span className={styles.legendItem}><span className={styles.legendSwatch} style={{ background: SERIES_DOWNLOAD }} />Download</span>
          <span className={styles.legendItem}><span className={`${styles.legendSwatch} ${styles.legendDashed}`} style={{ borderColor: SERIES_UPLOAD }} />Upload</span>
        </span>
      }
    >
      <ResponsiveContainer width="100%" height="100%">
        <LineChart data={history as HistorySample[]} margin={{ left: 0, right: 4, top: 4, bottom: 0 }}>
          <CartesianGrid vertical={false} stroke="var(--border-subtle)" />
          {TimeAxis({ domain })}
          <YAxis
            width={64}
            tickFormatter={(v: number) => formatBitsPerSec(v)}
            tick={AXIS_TICK}
            axisLine={false}
            tickLine={false}
            tickCount={3}
            domain={[0, (max: number) => Math.max(max * 1.1, 1250)]}
          />
          <Tooltip
            isAnimationActive={false}
            cursor={{ stroke: 'var(--border-default)', strokeWidth: 1 }}
            content={
              <TrendTooltip rows={[
                { key: 'rx', label: 'Download', color: SERIES_DOWNLOAD, format: formatBitsPerSec },
                { key: 'tx', label: 'Upload', color: SERIES_UPLOAD, format: formatBitsPerSec },
              ]} />
            }
          />
          <Line type="monotone" dataKey="rx" stroke={SERIES_DOWNLOAD} strokeWidth={2} dot={false} activeDot={{ r: 4 }} isAnimationActive={false} />
          {/* Dashed as a second, colour-independent cue for which line is which */}
          <Line type="monotone" dataKey="tx" stroke={SERIES_UPLOAD} strokeWidth={2} strokeDasharray="5 3" dot={false} activeDot={{ r: 4 }} isAnimationActive={false} />
        </LineChart>
      </ResponsiveContainer>
    </TrendCard>
  );
}

function CountTrend({ history, domain, title, dataKey, current, note }: {
  history: readonly HistorySample[];
  domain: TimeDomain;
  title: string;
  dataKey: 'connections';
  current: number | undefined;
  note?: string;
}) {
  return (
    <TrendCard title={title} value={<LiveNumber value={current ?? 0} format={v => Math.round(v).toLocaleString()} />} note={note} ready={history.length >= 2}>
      <ResponsiveContainer width="100%" height="100%">
        <LineChart data={history as HistorySample[]} margin={{ left: 0, right: 4, top: 4, bottom: 0 }}>
          <CartesianGrid vertical={false} stroke="var(--border-subtle)" />
          {TimeAxis({ domain })}
          <YAxis
            width={48}
            tick={AXIS_TICK}
            axisLine={false}
            tickLine={false}
            tickCount={3}
            allowDecimals={false}
            domain={[0, (max: number) => Math.max(Math.ceil(max * 1.1), 10)]}
          />
          <Tooltip
            isAnimationActive={false}
            cursor={{ stroke: 'var(--border-default)', strokeWidth: 1 }}
            content={
              <TrendTooltip rows={[
                { key: 'connections', label: 'Connections', format: v => v.toLocaleString() },
                { key: 'flows', label: 'Flows', format: v => v.toLocaleString() },
              ]} />
            }
          />
          <Line type="monotone" dataKey={dataKey} stroke="var(--color-primary)" strokeWidth={2} dot={false} activeDot={{ r: 4 }} isAnimationActive={false} />
        </LineChart>
      </ResponsiveContainer>
    </TrendCard>
  );
}

function NewFlowsTrend({ history, domain }: { history: readonly HistorySample[]; domain: TimeDomain }) {
  const total = history.reduce((s, h) => s + h.newFlows, 0);
  const minutes = history.length >= 2 ? (history.at(-1)!.t - history[0].t) / 60_000 : 0;
  return (
    <TrendCard
      title="New flows per poll"
      value={<LiveNumber value={total} format={v => Math.round(v).toLocaleString()} />}
      note={minutes >= 1 ? `in the last ${Math.round(minutes)} min` : 'since the page opened'}
      ready={history.length >= 2}
    >
      <ResponsiveContainer width="100%" height="100%">
        <BarChart data={history as HistorySample[]} margin={{ left: 0, right: 4, top: 4, bottom: 0 }}>
          <CartesianGrid vertical={false} stroke="var(--border-subtle)" />
          {TimeAxis({ domain })}
          <YAxis
            width={48}
            tick={AXIS_TICK}
            axisLine={false}
            tickLine={false}
            tickCount={3}
            allowDecimals={false}
            domain={[0, (max: number) => Math.max(max, 5)]}
          />
          <Tooltip
            isAnimationActive={false}
            cursor={{ fill: 'var(--bg-hover)' }}
            content={<TrendTooltip rows={[{ key: 'newFlows', label: 'New flows', format: v => v.toLocaleString() }]} />}
          />
          {/* Width from the window, not recharts' auto width: that is recomputed every tick and the bars wobble */}
          <Bar dataKey="newFlows" fill="var(--color-primary)" radius={[1, 1, 0, 0]} barSize={barSizeFor(domain)} isAnimationActive={false} />
        </BarChart>
      </ResponsiveContainer>
    </TrendCard>
  );
}

// ── Detections ──

const DETECTIONS_VISIBLE = 6;

function DetectionsCard({ detections, onSelect }: { detections: readonly Detection[]; onSelect: (d: Detection) => void }) {
  const [expanded, setExpanded] = useState(false);
  const shown = expanded ? detections : detections.slice(0, DETECTIONS_VISIBLE);
  return (
    <div className={`${styles.card} ${styles.detectionsCard}`}>
      <div className={styles.cardHead}>
        <span className={styles.cardTitle}>Detections</span>
        <span className={styles.cardHint}>
          IDS over the router's full table — click one to filter, <Link to="/security">history on Security</Link>
        </span>
      </div>
      {detections.length === 0 ? (
        <div className={styles.clearState}>
          <MdiIcon path={mdiShieldCheckOutline} size={20} />
          <div>
            <div className={styles.clearTitle}>Nothing unusual right now</div>
            <div className={styles.clearText}>Watching for scans and sweeps, threat-intel matches, Tor, risky services on the internet, DNS bypass, lateral movement, mining pools, bulk uploads and busy unclassified flows.</div>
          </div>
        </div>
      ) : (
        <ul className={styles.detectionList}>
          {shown.map(d => {
            const meta = SEVERITY_META[d.severity];
            return (
              <li key={d.id} className={styles.detectionRow}>
                <button type="button" className={styles.detection} onClick={() => onSelect(d)} title="Filter the table to this detection">
                  <span className={`${styles.detectionIcon} ${meta.className}`} aria-label={meta.label}>
                    <MdiIcon path={meta.icon} size={14} />
                  </span>
                  <span className={styles.detectionText}>
                    <span className={styles.detectionTitle}>{d.title}</span>
                    <span className={styles.detectionDetail}>{d.detail}</span>
                  </span>
                </button>
                {d.incidentId !== null && (
                  <Link to={`/security?incident=${d.incidentId}`} className={styles.detectionLink} title="Open the recorded incident" aria-label="Open the recorded incident">
                    <MdiIcon path={mdiHistory} size={14} />
                  </Link>
                )}
              </li>
            );
          })}
        </ul>
      )}
      {detections.length > DETECTIONS_VISIBLE && (
        <button type="button" className={styles.moreBtn} onClick={() => setExpanded(e => !e)}>
          {expanded ? 'Show fewer' : `Show all ${detections.length}`}
        </button>
      )}
    </div>
  );
}

// ── Composition ──

function CompositionCard({ rows }: { rows: readonly ActiveConnectionDto[] }) {
  const comp = useMemo(() => composition(rows), [rows]);
  return (
    <div className={styles.card}>
      <div className={styles.cardHead}>
        <span className={styles.cardTitle}>Composition</span>
        <span className={styles.cardHint}>Share of tracked connections</span>
      </div>
      <div className={styles.compGrid}>
        <CompositionGroup title="Scope" rows={comp.scope} icon={label => (label === 'Router' ? <MdiIcon path={mdiRouter} size={12} /> : null)} />
        <CompositionGroup title="Protocol" rows={comp.protocols} />
        <CompositionGroup title="IP version" rows={comp.families} />
        <CompositionGroup title="TCP state" rows={comp.tcpStates} />
      </div>
    </div>
  );
}

const COMPOSITION_ROWS = 4;

/** Keeps every group the same height: the long tail folds into a single "Other" row. */
function foldTail(rows: CompositionRow[]): CompositionRow[] {
  if (rows.length <= COMPOSITION_ROWS) return rows;
  const head = rows.slice(0, COMPOSITION_ROWS - 1);
  const rest = rows.slice(COMPOSITION_ROWS - 1);
  return [...head, { label: 'Other', value: rest.reduce((s, r) => s + r.value, 0), members: rest.map(r => r.label) }];
}

function CompositionGroup({ title, rows: allRows, icon }: { title: string; rows: CompositionRow[]; icon?: (label: string) => ReactNode }) {
  const rows = foldTail(allRows);
  const total = rows.reduce((s, r) => s + r.value, 0);
  return (
    <div className={styles.compGroup}>
      <div className={styles.compTitle}>{title}</div>
      {rows.length === 0 ? (
        <div className={styles.muted}>—</div>
      ) : rows.map(r => {
        const pct = total > 0 ? (r.value / total) * 100 : 0;
        return (
          <div key={r.label} className={styles.compRow} title={`${r.members ? r.members.join(', ') : r.label}: ${r.value.toLocaleString()} connections`}>
            <span className={styles.compLabel}>{icon?.(r.label)}{r.label}</span>
            <span className={styles.compBar}><span className={styles.barFill} style={{ width: `${pct}%` }} /></span>
            <span className={styles.compValue}>{pct >= 10 ? Math.round(pct) : pct.toFixed(1)}%</span>
          </div>
        );
      })}
    </div>
  );
}

// ── Top-N breakdowns ──

function BreakdownCard({ title, items, metric, selected, onToggle, icon, emptyText }: {
  title: string;
  items: BreakdownItem[];
  metric: InsightMetric;
  selected: ReadonlySet<string>;
  onToggle: (key: string) => void;
  icon: (item: BreakdownItem) => ReactNode;
  emptyText?: string;
}) {
  const top = topBy(items, metric, TOP_N);
  const max = Math.max(...top.map(i => metricValue(i, metric)), 0);
  const total = items.reduce((s, i) => s + metricValue(i, metric), 0);
  return (
    <div className={styles.card}>
      <div className={styles.cardHead}>
        <span className={styles.cardTitle}>{title}</span>
        <span className={styles.cardHint}>{items.length.toLocaleString()}</span>
      </div>
      {top.length === 0 || max === 0 ? (
        <div className={styles.emptyList}>{top.length === 0 ? (emptyText ?? 'Nothing to show') : 'No traffic in the last poll'}</div>
      ) : (
        <ul className={styles.rankList}>
          {top.map(item => {
            const value = metricValue(item, metric);
            const isSelected = selected.has(item.key);
            return (
              <li key={item.key}>
                <button
                  type="button"
                  className={`${styles.rankRow} ${isSelected ? styles.rankRowActive : ''}`}
                  onClick={() => onToggle(item.key)}
                  aria-pressed={isSelected}
                  title={`${item.label}${item.sublabel ? ` · ${item.sublabel}` : ''}\n${formatBitsPerSec(item.rate)} · ${formatBytes(item.volume)} · ${item.connections.toLocaleString()} connections\nClick to ${isSelected ? 'remove the' : 'add a'} filter`}
                >
                  <span className={styles.rankIcon}>{icon(item)}</span>
                  <span className={styles.rankLabel}>{item.label}</span>
                  <span className={styles.rankValue}>
                    {formatMetric(value, metric)}
                    {total > 0 && <span className={styles.rankShare}>{Math.round((value / total) * 100)}%</span>}
                  </span>
                  <span className={styles.barTrack}><span className={styles.barFill} style={{ width: `${(value / max) * 100}%` }} /></span>
                </button>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
