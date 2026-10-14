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
import type { ActiveConnectionDto } from '../../api';
import { MdiIcon } from '../MdiIcon';
import { AppIcon, AsnIcon } from '../AppIcons';
import { formatBytes, formatBitsPerSec } from '../../utils';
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
const SERIES_DOWNLOAD = '#3b82f6';
const SERIES_UPLOAD = '#dd6b20';

const COLLAPSE_STORAGE_KEY = 'connections-insights-collapsed-v1';
const METRIC_STORAGE_KEY = 'connections-insights-metric-v1';
const TOP_N = 6;

const METRICS: { id: InsightMetric; label: string }[] = [
  { id: 'rate', label: 'Rate' },
  { id: 'volume', label: 'Volume' },
  { id: 'connections', label: 'Conns' },
];

function loadBool(key: string): boolean {
  try { return localStorage.getItem(key) === '1'; } catch { return false; }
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

function formatClock(t: number): string {
  return new Date(t).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
}

export interface ConnectionInsightsProps {
  rows: readonly ActiveConnectionDto[];
  history: readonly HistorySample[];
  detections: readonly Detection[];
  newFlowCount: number;
  /** What the trend charts cover — they follow only the client filter, never the table filters. */
  trendScope: string;
  renderClientIcon: (c: ActiveConnectionDto) => ReactNode;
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
}

export function ConnectionInsights(props: ConnectionInsightsProps) {
  const { rows, history, detections, newFlowCount } = props;
  const [collapsed, setCollapsed] = useState(() => loadBool(COLLAPSE_STORAGE_KEY));
  const [metric, setMetric] = useState<InsightMetric>(loadMetric);

  useEffect(() => {
    try { localStorage.setItem(COLLAPSE_STORAGE_KEY, collapsed ? '1' : '0'); } catch { /* ignore */ }
  }, [collapsed]);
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
        <button
          type="button"
          className={styles.collapseBtn}
          onClick={() => setCollapsed(c => !c)}
          aria-expanded={!collapsed}
        >
          <MdiIcon path={collapsed ? mdiChevronRight : mdiChevronDown} size={16} />
          <span className={styles.headerTitle}>Insights</span>
        </button>
        <div className={styles.headerSummary}>
          {severityCounts.critical > 0 && <SeverityPill severity="critical" count={severityCounts.critical} />}
          {severityCounts.warning > 0 && <SeverityPill severity="warning" count={severityCounts.warning} />}
          {severityCounts.info > 0 && <SeverityPill severity="info" count={severityCounts.info} />}
          {detections.length === 0 && (
            <span className={styles.allClear}>
              <MdiIcon path={mdiShieldCheckOutline} size={13} /> No detections
            </span>
          )}
          <span className={styles.newFlows} title="Client → destination pairs that appeared in the last minute">
            {newFlowCount.toLocaleString()} new / min
          </span>
          <span className={styles.newFlows} title="Trends follow the client filter only; the cards below follow every table filter">
            · Trends: {props.trendScope}
          </span>
        </div>
        {!collapsed && (
          <div className={styles.segmented} role="radiogroup" aria-label="Rank breakdowns by">
            {METRICS.map(m => (
              <button
                key={m.id}
                type="button"
                role="radio"
                aria-checked={metric === m.id}
                className={`${styles.segment} ${metric === m.id ? styles.segmentActive : ''}`}
                onClick={() => setMetric(m.id)}
              >
                {m.label}
              </button>
            ))}
          </div>
        )}
      </div>

      {!collapsed && (
        <div className={styles.body}>
          <div className={styles.trendGrid}>
            <ThroughputTrend history={history} />
            <CountTrend
              history={history}
              title="Open connections"
              dataKey="connections"
              current={history.at(-1)?.connections}
              note={history.length > 0 ? `${history.at(-1)!.flows.toLocaleString()} flows` : undefined}
            />
            <NewFlowsTrend history={history} />
          </div>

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
              icon={item => props.renderClientIcon(item.sample)}
            />
            <BreakdownCard
              title="Countries"
              items={groupBy(open, c => (c.isRouterOriginated ? null : c.countryCode), c => c.countryName ?? c.countryCode ?? '')}
              metric={metric}
              selected={props.selected.countries}
              onToggle={props.onToggleCountry}
              icon={item => <Flag code={item.key} />}
              emptyText="No geolocated destinations"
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
        {ready ? children : <div className={styles.trendEmpty}>Collecting samples… the trend fills in every 5 s</div>}
      </div>
    </div>
  );
}

function ThroughputTrend({ history }: { history: readonly HistorySample[] }) {
  const last = history.at(-1);
  return (
    <TrendCard
      title="Throughput"
      ready={history.length >= 2}
      value={
        <span className={styles.dualValue}>
          <span><span className={styles.arrow}>↓</span>{formatBitsPerSec(last?.rx ?? 0)}</span>
          <span><span className={styles.arrow}>↑</span>{formatBitsPerSec(last?.tx ?? 0)}</span>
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
          <XAxis dataKey="t" hide />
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

function CountTrend({ history, title, dataKey, current, note }: {
  history: readonly HistorySample[];
  title: string;
  dataKey: 'connections';
  current: number | undefined;
  note?: string;
}) {
  return (
    <TrendCard title={title} value={(current ?? 0).toLocaleString()} note={note} ready={history.length >= 2}>
      <ResponsiveContainer width="100%" height="100%">
        <LineChart data={history as HistorySample[]} margin={{ left: 0, right: 4, top: 4, bottom: 0 }}>
          <CartesianGrid vertical={false} stroke="var(--border-subtle)" />
          <XAxis dataKey="t" hide />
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

function NewFlowsTrend({ history }: { history: readonly HistorySample[] }) {
  const total = history.reduce((s, h) => s + h.newFlows, 0);
  const minutes = history.length >= 2 ? (history.at(-1)!.t - history[0].t) / 60_000 : 0;
  return (
    <TrendCard
      title="New flows per poll"
      value={total.toLocaleString()}
      note={minutes >= 1 ? `in the last ${Math.round(minutes)} min` : 'since the page opened'}
      ready={history.length >= 2}
    >
      <ResponsiveContainer width="100%" height="100%">
        <BarChart data={history as HistorySample[]} margin={{ left: 0, right: 4, top: 4, bottom: 0 }} barCategoryGap={1}>
          <CartesianGrid vertical={false} stroke="var(--border-subtle)" />
          <XAxis dataKey="t" hide />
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
          <Bar dataKey="newFlows" fill="var(--color-primary)" radius={[2, 2, 0, 0]} maxBarSize={14} isAnimationActive={false} />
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
