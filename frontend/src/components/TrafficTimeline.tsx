import { useState, useMemo, useCallback } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api, type TrafficTimelineDto, type TopTalkerTimelineDto } from '../api';
import { formatBytes, formatBitsPerSec } from '../utils';
import { getAppColor, useFaviconColors, AppIcon } from './AppIcons';
import { DeviceIcon, guessIcon } from './DeviceIcon';
import { pollIntervalFor } from './TimeRangeSelector';
import { useLiveWindow, toLiveSeries } from '../hooks/useLive';
import {
    ResponsiveContainer,
    LineChart,
    Line,
    XAxis,
    YAxis,
    CartesianGrid,
    Tooltip,
} from 'recharts';
import { mdiTrendingUp, mdiAccountMultiple, mdiFlash } from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import { Tabs } from './ui';
import styles from './TrafficTimeline.module.css';

// Distinct palette for talkers (clients by IP)
const TALKER_COLORS = [
    '#4da6ff', '#a78bfa', '#f5a623', '#00b373', '#f03d3d',
    '#00b4d8', '#e879f9', '#facc15', '#34d399', '#f97316',
];

type ViewMode = 'applications' | 'talkers';

interface Props {
    hours: number;
    deviceId?: string;
    externalOnly?: boolean;
}

function formatTime(timestamp: string, hours: number): string {
    const d = new Date(timestamp);
    if (hours <= 1) return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
    if (hours <= 24) return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
    return d.toLocaleDateString([], { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
}

/** Bucket width of /traffic/timeseries and /timeseries/talkers for a range — mirrors TrafficController. */
function timelineBucketMs(hours: number): number {
    const seconds = hours <= 0.25 ? 10 : hours <= 1 ? 30 : hours <= 6 ? 120 : hours <= 24 ? 300 : hours <= 168 ? 1800 : 3600;
    return seconds * 1000;
}

/** Sliding x-domain for a timeline: two buckets plus one poll behind now, so complete data always reaches the edge. */
function useTimelineWindow(hours: number): [number, number] {
    const bucketMs = timelineBucketMs(hours);
    return useLiveWindow(hours * 3_600_000, 2 * bucketMs + pollIntervalFor(hours));
}

type TimelineRow = Record<string, number> & { t: number };

function zeroRow(names: string[]) {
    return (t: number): TimelineRow => {
        const row = { t, Total: 0 } as TimelineRow;
        for (const n of names) row[n] = 0;
        return row;
    };
}

function formatPeakTime(iso: string | null): string {
    if (!iso) return '';
    const d = new Date(iso);
    return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
}

/* ── Custom tooltip matching UniFi elevation-2 dropdown style ── */
interface CustomTooltipProps {
    active?: boolean;
    payload?: Array<{ dataKey?: string | number; value?: number; color?: string }>;
    label?: string | number;
    hours: number;
    colorMap: Record<string, string>;
    nameMap?: Record<string, string>;
}

function CustomTooltip({ active, payload, label, hours, colorMap, nameMap }: CustomTooltipProps) {
    if (!active || !payload || payload.length === 0) return null;
    const sorted = [...payload]
        .filter(p => (p.value ?? 0) > 0)
        .sort((a, b) => (b.value ?? 0) - (a.value ?? 0));
    const total = sorted.filter(p => p.dataKey !== 'Total').reduce((sum, p) => sum + (p.value ?? 0), 0);

    return (
        <div className={styles.tooltip}>
            <div className={styles.tooltipTime}>{typeof label === 'number' ? formatTime(new Date(label).toISOString(), hours) : label}</div>
            <div className={styles.tooltipList}>
                {sorted.slice(0, 8).map(entry => {
                    const name = entry.dataKey as string;
                    const displayName = nameMap?.[name] ?? name;
                    const color = colorMap[name] ?? '#6b7280';
                    return (
                        <div key={name} className={styles.tooltipRow}>
                            <span className={styles.tooltipDot} style={{ background: color }} />
                            <span className={styles.tooltipName}>{displayName}</span>
                            <span className={styles.tooltipValue}>{formatBitsPerSec(entry.value ?? 0)}</span>
                        </div>
                    );
                })}
            </div>
            {total > 0 && (
                <div className={styles.tooltipTotal}>
                    <span>Total</span>
                    <span>{formatBitsPerSec(total)}</span>
                </div>
            )}
        </div>
    );
}

export function TrafficTimeline({ hours, deviceId, externalOnly }: Props) {
    const [mode, setMode] = useState<ViewMode>('applications');
    const [hiddenSeries, setHiddenSeries] = useState<Set<string>>(new Set());

    const { data: appData } = useQuery({
        queryKey: ['traffic-timeline', hours, deviceId, externalOnly],
        queryFn: () => api.getTrafficTimeline(hours, 10, deviceId, externalOnly),
        refetchInterval: pollIntervalFor(hours),
        enabled: mode === 'applications',
    });

    const { data: talkerData } = useQuery({
        queryKey: ['traffic-timeline-talkers', hours, deviceId, externalOnly],
        queryFn: () => api.getTopTalkersTimeline(hours, 10, deviceId, externalOnly),
        refetchInterval: pollIntervalFor(hours),
        enabled: mode === 'talkers',
    });

    const toggleSeries = useCallback((name: string) => {
        setHiddenSeries((prev: Set<string>) => {
            const next = new Set(prev);
            if (next.has(name)) next.delete(name);
            else next.add(name);
            return next;
        });
    }, []);

    const handleModeChange = useCallback((m: ViewMode) => {
        setMode(m);
        setHiddenSeries(new Set());
    }, []);

    const peakData = mode === 'applications' ? appData : talkerData;

    return (
        <div className={styles.wrapper}>
            {/* ── Header: tabs + peak stat ── */}
            <div className={styles.header}>
                <Tabs
                    size="small"
                    value={mode}
                    onChange={handleModeChange}
                    items={[
                        { id: 'applications', label: 'By Application', icon: mdiTrendingUp },
                        { id: 'talkers', label: 'By Client', icon: mdiAccountMultiple },
                    ]}
                    trailing={peakData && peakData.peakTime && (
                        <div className={styles.peakStat}>
                            <MdiIcon path={mdiFlash} size={12} className={styles.peakIcon} />
                            <span className={styles.peakValue}>{formatBitsPerSec(peakData.peakBytesPerSec)}</span>
                            <span className={styles.peakTime}>peak at {formatPeakTime(peakData.peakTime)}</span>
                        </div>
                    )}
                />
            </div>

            {/* ── Chart + legend ── */}
            <div className={styles.chartArea}>
                {mode === 'applications' ? (
                    <AppTimelineChart
                        data={appData}
                        hours={hours}
                        hiddenSeries={hiddenSeries}
                        onToggleSeries={toggleSeries}
                    />
                ) : (
                    <TalkerTimelineChart
                        data={talkerData}
                        hours={hours}
                        hiddenSeries={hiddenSeries}
                        onToggleSeries={toggleSeries}
                    />
                )}
            </div>
        </div>
    );
}

/* ── Application stacked area chart ── */

interface AppChartProps {
    data: TrafficTimelineDto | undefined;
    hours: number;
    hiddenSeries: Set<string>;
    onToggleSeries: (name: string) => void;
}

function AppTimelineChart({ data, hours, hiddenSeries, onToggleSeries }: AppChartProps) {
    const [hoveredSeries, setHoveredSeries] = useState<string | null>(null);
    const [windowStart, windowEnd] = useTimelineWindow(hours);
    const seriesNamesList = useMemo(() => data?.seriesNames ?? [], [data]);
    const colorVersion = useFaviconColors(seriesNamesList);

    const { chartData, seriesNames, colorMap, totalByApp } = useMemo(() => {
        if (!data || data.points.length === 0)
            return { chartData: [], seriesNames: [] as string[], colorMap: {} as Record<string, string>, totalByApp: {} as Record<string, number> };

        const names = data.seriesNames;
        const colors: Record<string, string> = {};
        const totals: Record<string, number> = {};
        for (const n of names) {
            colors[n] = n === 'Other' ? '#6b7280' : getAppColor(n);
            totals[n] = 0;
        }

        const rows = data.points.map(pt => {
            const row = { t: Date.parse(pt.timestamp) } as TimelineRow;
            let pointTotal = 0;
            for (const n of names) row[n] = 0;
            for (const s of pt.series) {
                if (names.includes(s.name)) {
                    const val = s.txBytes + s.rxBytes;
                    row[s.name] = val;
                    totals[s.name] += val;
                    pointTotal += val;
                }
            }
            row['Total'] = pointTotal;
            return row;
        });

        const style = getComputedStyle(document.documentElement);
        colors['Total'] = style.getPropertyValue('--chart-total-line').trim() || '#ffffff';
        const series = toLiveSeries(rows, timelineBucketMs(hours), zeroRow(names));
        return { chartData: series, seriesNames: names, colorMap: colors, totalByApp: totals };
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [data, hours, colorVersion]);

    if (!data || chartData.length < 2) {
        return <div className={styles.noData}>Waiting for traffic data…</div>;
    }

    const visibleSeries = seriesNames.filter((n: string) => !hiddenSeries.has(n));

    const showTotal = !hiddenSeries.has('Total');

    return (
        <div className={styles.chartLayout}>
            <div className={styles.chartWrap}>
                <ResponsiveContainer width="100%" height="100%">
                    <LineChart data={chartData} margin={{ left: 0, right: 8, top: 8, bottom: 0 }}>
                        <CartesianGrid
                            horizontal
                            vertical={false}
                            stroke="var(--border-subtle)"
                            strokeDasharray="none"
                        />
                        <XAxis
                            dataKey="t"
                            type="number"
                            scale="time"
                            domain={[windowStart, windowEnd]}
                            allowDataOverflow
                            tickFormatter={(v: number) => formatTime(new Date(v).toISOString(), hours)}
                            stroke="none"
                            fontSize={10}
                            tick={{ fill: 'var(--chart-axis-tick)' }}
                            tickLine={false}
                            axisLine={{ stroke: 'var(--border-default)' }}
                            interval="preserveStartEnd"
                            minTickGap={80}
                            dy={6}
                        />
                        <YAxis
                            type="number"
                            domain={[0, (max: number) => Math.max(max * 1.15, 128)]}
                            width={80}
                            tickFormatter={(v: number) => formatBitsPerSec(v)}
                            stroke="none"
                            fontSize={10}
                            tick={{ fill: 'var(--chart-axis-tick)' }}
                            axisLine={false}
                            tickLine={false}
                            tickCount={4}
                        />
                        <Tooltip
                            content={<CustomTooltip hours={hours} colorMap={colorMap} />}
                            cursor={{ stroke: 'var(--border-default)', strokeWidth: 1 }}
                            isAnimationActive={false}
                        />
                        {showTotal && (
                            <Line
                                type="monotone"
                                dataKey="Total"
                                stroke={colorMap['Total'] || '#ffffff'}
                                strokeWidth={hoveredSeries === 'Total' ? 3 : 2}
                                strokeOpacity={hoveredSeries && hoveredSeries !== 'Total' ? 0.2 : 1}
                                strokeDasharray="4 2"
                                dot={false}
                                isAnimationActive={false}
                            />
                        )}
                        {visibleSeries.map(name => (
                            <Line
                                key={name}
                                type="monotone"
                                dataKey={name}
                                stroke={colorMap[name]}
                                strokeWidth={hoveredSeries === name ? 3 : 1.5}
                                strokeOpacity={hoveredSeries && hoveredSeries !== name ? 0.2 : 1}
                                dot={false}
                                isAnimationActive={false}
                            />
                        ))}
                    </LineChart>
                </ResponsiveContainer>
            </div>

            {/* ── Legend (right side on desktop, below on mobile) ── */}
            <div className={styles.legend} onMouseLeave={() => setHoveredSeries(null)}>
                <div
                    className={`${styles.legendItem} ${hiddenSeries.has('Total') ? styles.legendItemDimmed : ''}`}
                    onClick={() => onToggleSeries('Total')}
                    onMouseEnter={() => setHoveredSeries('Total')}
                >
                    <span className={styles.legendDot} style={{ background: colorMap['Total'] || '#ffffff', borderStyle: 'dashed' }} />
                    <span className={styles.legendName}>Total</span>
                </div>
                {seriesNames.map((name: string) => (
                    <div
                        key={name}
                        className={`${styles.legendItem} ${hiddenSeries.has(name) ? styles.legendItemDimmed : ''}`}
                        onClick={() => onToggleSeries(name)}
                        onMouseEnter={() => setHoveredSeries(name)}
                    >
                        <span className={styles.legendDot} style={{ background: colorMap[name] }} />
                        <span className={styles.legendIcon}>
                            <AppIcon name={name} size={14} />
                        </span>
                        <span className={styles.legendName}>{name}</span>
                        <span className={styles.legendBytes}>{formatBytes(totalByApp[name] ?? 0)}</span>
                    </div>
                ))}
            </div>
        </div>
    );
}

/* ── Top Talkers (by client IP) stacked area chart ── */

interface TalkerChartProps {
    data: TopTalkerTimelineDto | undefined;
    hours: number;
    hiddenSeries: Set<string>;
    onToggleSeries: (name: string) => void;
}

function TalkerTimelineChart({ data, hours, hiddenSeries, onToggleSeries }: TalkerChartProps) {
    const [hoveredSeries, setHoveredSeries] = useState<string | null>(null);
    const [windowStart, windowEnd] = useTimelineWindow(hours);
    const { chartData, talkerNames, colorMap, nameMap, iconMap, totalByKey } = useMemo(() => {
        if (!data || data.points.length === 0)
            return { chartData: [], talkerNames: [] as string[], colorMap: {} as Record<string, string>, nameMap: {} as Record<string, string>, iconMap: {} as Record<string, string>, totalByKey: {} as Record<string, number> };

        const nm: Record<string, string> = {};
        const icm: Record<string, string> = {};
        const allKeys: string[] = [];
        const totals: Record<string, number> = {};
        for (const t of data.talkers) {
            // Backend now sends canonical key (hostname) as series name
            const key = t.hostname || t.ip;
            nm[key] = t.hostname || t.ip;
            icm[key] = (!t.icon || t.icon === 'unknown') ? guessIcon(t.hostname, null) : t.icon;
            allKeys.push(key);
            totals[key] = t.totalBytes;
        }

        const seriesKeys = new Set<string>();
        for (const pt of data.points) {
            for (const s of pt.series) seriesKeys.add(s.name);
        }
        const names = [...allKeys.filter(k => seriesKeys.has(k))];
        if (seriesKeys.has('Other')) names.push('Other');

        const colors: Record<string, string> = {};
        names.forEach((key, i) => {
            colors[key] = key === 'Other' ? '#6b7280' : TALKER_COLORS[i % TALKER_COLORS.length];
        });
        nm['Other'] = 'Other';
        icm['Other'] = 'unknown';
        totals['Other'] = 0;

        const rows = data.points.map(pt => {
            const row = { t: Date.parse(pt.timestamp) } as TimelineRow;
            let pointTotal = 0;
            for (const n of names) row[n] = 0;
            for (const s of pt.series) {
                if (names.includes(s.name)) {
                    const val = s.txBytes + s.rxBytes;
                    row[s.name] = val;
                    pointTotal += val;
                }
            }
            row['Total'] = pointTotal;
            return row;
        });

        const style = getComputedStyle(document.documentElement);
        colors['Total'] = style.getPropertyValue('--chart-total-line').trim() || '#ffffff';
        nm['Total'] = 'Total';
        const series = toLiveSeries(rows, timelineBucketMs(hours), zeroRow(names));
        return { chartData: series, talkerNames: names, colorMap: colors, nameMap: nm, iconMap: icm, totalByKey: totals };
    }, [data, hours]);

    if (!data || chartData.length < 2) {
        return <div className={styles.noData}>Waiting for traffic data…</div>;
    }

    const visibleSeries = talkerNames.filter((n: string) => !hiddenSeries.has(n));

    const showTotal = !hiddenSeries.has('Total');

    return (
        <div className={styles.chartLayout}>
            <div className={styles.chartWrap}>
                <ResponsiveContainer width="100%" height="100%">
                    <LineChart data={chartData} margin={{ left: 0, right: 8, top: 8, bottom: 0 }}>
                        <CartesianGrid
                            horizontal
                            vertical={false}
                            stroke="var(--border-subtle)"
                            strokeDasharray="none"
                        />
                        <XAxis
                            dataKey="t"
                            type="number"
                            scale="time"
                            domain={[windowStart, windowEnd]}
                            allowDataOverflow
                            tickFormatter={(v: number) => formatTime(new Date(v).toISOString(), hours)}
                            stroke="none"
                            fontSize={10}
                            tick={{ fill: 'var(--chart-axis-tick)' }}
                            tickLine={false}
                            axisLine={{ stroke: 'var(--border-default)' }}
                            interval="preserveStartEnd"
                            minTickGap={80}
                            dy={6}
                        />
                        <YAxis
                            type="number"
                            domain={[0, (max: number) => Math.max(max * 1.15, 128)]}
                            width={80}
                            tickFormatter={(v: number) => formatBitsPerSec(v)}
                            stroke="none"
                            fontSize={10}
                            tick={{ fill: 'var(--chart-axis-tick)' }}
                            axisLine={false}
                            tickLine={false}
                            tickCount={4}
                        />
                        <Tooltip
                            content={<CustomTooltip hours={hours} colorMap={colorMap} nameMap={nameMap} />}
                            cursor={{ stroke: 'var(--border-default)', strokeWidth: 1 }}
                            isAnimationActive={false}
                        />
                        {showTotal && (
                            <Line
                                type="monotone"
                                dataKey="Total"
                                stroke={colorMap['Total'] || '#ffffff'}
                                strokeWidth={hoveredSeries === 'Total' ? 3 : 2}
                                strokeOpacity={hoveredSeries && hoveredSeries !== 'Total' ? 0.2 : 1}
                                strokeDasharray="4 2"
                                dot={false}
                                isAnimationActive={false}
                            />
                        )}
                        {visibleSeries.map(k => (
                            <Line
                                key={k}
                                type="monotone"
                                dataKey={k}
                                stroke={colorMap[k]}
                                strokeWidth={hoveredSeries === k ? 3 : 1.5}
                                strokeOpacity={hoveredSeries && hoveredSeries !== k ? 0.2 : 1}
                                dot={false}
                                isAnimationActive={false}
                            />
                        ))}
                    </LineChart>
                </ResponsiveContainer>
            </div>

            {/* ── Legend ── */}
            <div className={styles.legend} onMouseLeave={() => setHoveredSeries(null)}>
                <div
                    className={`${styles.legendItem} ${hiddenSeries.has('Total') ? styles.legendItemDimmed : ''}`}
                    onClick={() => onToggleSeries('Total')}
                    onMouseEnter={() => setHoveredSeries('Total')}
                >
                    <span className={styles.legendDot} style={{ background: colorMap['Total'] || '#ffffff', borderStyle: 'dashed' }} />
                    <span className={styles.legendName}>Total</span>
                </div>
                {talkerNames.map(key => (
                    <div
                        key={key}
                        className={`${styles.legendItem} ${hiddenSeries.has(key) ? styles.legendItemDimmed : ''}`}
                        onClick={() => onToggleSeries(key)}
                        onMouseEnter={() => setHoveredSeries(key)}
                    >
                        <span className={styles.legendDot} style={{ background: colorMap[key] }} />
                        <span className={styles.legendIcon}>
                            <DeviceIcon icon={iconMap[key] || 'unknown'} size={14} />
                        </span>
                        <span className={styles.legendName}>{nameMap[key] || key}</span>
                        <span className={styles.legendBytes}>
                            {formatBytes(totalByKey[key] ?? 0)}
                        </span>
                    </div>
                ))}
            </div>
        </div>
    );
}
