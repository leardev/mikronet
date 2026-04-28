import { useState, useMemo, useCallback } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api, type TrafficTimelineDto, type TopTalkerTimelineDto } from '../api';
import { formatBytes, formatBitsPerSec } from '../utils';
import { getAppColor, useFaviconColors, AppIcon } from './AppIcons';
import { DeviceIcon, guessIcon } from './DeviceIcon';
import {
    ResponsiveContainer,
    AreaChart,
    Area,
    XAxis,
    YAxis,
    CartesianGrid,
    Tooltip,
    type TooltipProps,
} from 'recharts';
import { TrendingUp, Users, Zap } from 'lucide-react';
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
}

function formatTime(timestamp: string, hours: number): string {
    const d = new Date(timestamp);
    if (hours <= 1) return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
    if (hours <= 24) return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
    return d.toLocaleDateString([], { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
}

function formatPeakTime(iso: string | null): string {
    if (!iso) return '';
    const d = new Date(iso);
    return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
}

/* ── Custom tooltip matching UniFi elevation-2 dropdown style ── */
function CustomTooltip(
    { active, payload, label, colorMap, nameMap }:
        TooltipProps<number, string> & { colorMap: Record<string, string>; nameMap?: Record<string, string> }
) {
    if (!active || !payload || payload.length === 0) return null;
    const sorted = [...payload]
        .filter(p => (p.value ?? 0) > 0)
        .sort((a, b) => (b.value ?? 0) - (a.value ?? 0));
    const total = sorted.reduce((sum, p) => sum + (p.value ?? 0), 0);

    return (
        <div className={styles.tooltip}>
            <div className={styles.tooltipTime}>{label}</div>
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

export function TrafficTimeline({ hours, deviceId }: Props) {
    const [mode, setMode] = useState<ViewMode>('applications');
    const [hiddenSeries, setHiddenSeries] = useState<Set<string>>(new Set());

    const { data: appData } = useQuery({
        queryKey: ['traffic-timeline', hours, deviceId],
        queryFn: () => api.getTrafficTimeline(hours, 10, deviceId),
        refetchInterval: 10_000,
        enabled: mode === 'applications',
    });

    const { data: talkerData } = useQuery({
        queryKey: ['traffic-timeline-talkers', hours, deviceId],
        queryFn: () => api.getTopTalkersTimeline(hours, 10, deviceId),
        refetchInterval: 10_000,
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
                <div className={styles.tabBar}>
                    <button
                        className={`${styles.tab} ${mode === 'applications' ? styles.tabActive : ''}`}
                        onClick={() => handleModeChange('applications')}
                    >
                        <TrendingUp size={13} />
                        By Application
                    </button>
                    <button
                        className={`${styles.tab} ${mode === 'talkers' ? styles.tabActive : ''}`}
                        onClick={() => handleModeChange('talkers')}
                    >
                        <Users size={13} />
                        By Client
                    </button>
                </div>

                {peakData && peakData.peakTime && (
                    <div className={styles.peakStat}>
                        <Zap size={12} className={styles.peakIcon} />
                        <span className={styles.peakValue}>{formatBitsPerSec(peakData.peakBytesPerSec)}</span>
                        <span className={styles.peakTime}>peak at {formatPeakTime(peakData.peakTime)}</span>
                    </div>
                )}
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
            const row: Record<string, string | number> = {
                time: formatTime(pt.timestamp, hours),
                _ts: pt.timestamp,
            };
            for (const n of names) row[n] = 0;
            for (const s of pt.series) {
                if (names.includes(s.name)) {
                    const val = s.txBytes + s.rxBytes;
                    row[s.name] = val;
                    totals[s.name] += val;
                }
            }
            return row;
        });

        return { chartData: rows, seriesNames: names, colorMap: colors, totalByApp: totals };
    }, [data, hours, colorVersion]);

    if (!data || chartData.length < 2) {
        return <div className={styles.noData}>Waiting for traffic data…</div>;
    }

    const visibleSeries = seriesNames.filter((n: string) => !hiddenSeries.has(n));

    return (
        <div className={styles.chartLayout}>
            <div className={styles.chartWrap}>
                <ResponsiveContainer width="100%" height={240}>
                    <AreaChart data={chartData} margin={{ left: 0, right: 8, top: 8, bottom: 0 }}>
                        <defs>
                            {visibleSeries.map(name => (
                                <linearGradient key={name} id={`tl-${name.replace(/[^a-zA-Z0-9]/g, '_')}`} x1="0" y1="0" x2="0" y2="1">
                                    <stop offset="0%" stopColor={colorMap[name]} stopOpacity={0.3} />
                                    <stop offset="100%" stopColor={colorMap[name]} stopOpacity={0.03} />
                                </linearGradient>
                            ))}
                        </defs>
                        <CartesianGrid
                            horizontal
                            vertical={false}
                            stroke="var(--border-subtle)"
                            strokeDasharray="none"
                        />
                        <XAxis
                            dataKey="time"
                            stroke="none"
                            fontSize={10}
                            tick={{ fill: '#6b7280' }}
                            tickLine={false}
                            axisLine={{ stroke: 'var(--border-default)' }}
                            interval="preserveStartEnd"
                            minTickGap={80}
                            dy={6}
                        />
                        <YAxis
                            type="number"
                            domain={[0, (max: number) => Math.max(max * 1.15, 128)]}
                            width={52}
                            tickFormatter={(v: number) => formatBitsPerSec(v)}
                            stroke="none"
                            fontSize={10}
                            tick={{ fill: '#6b7280' }}
                            axisLine={false}
                            tickLine={false}
                            tickCount={4}
                        />
                        <Tooltip
                            content={<CustomTooltip colorMap={colorMap} />}
                            cursor={{ stroke: 'var(--border-default)', strokeWidth: 1 }}
                            isAnimationActive={false}
                        />
                        {visibleSeries.map(name => (
                            <Area
                                key={name}
                                type="monotone"
                                dataKey={name}
                                stackId="1"
                                stroke={colorMap[name]}
                                strokeWidth={1.5}
                                fill={`url(#tl-${name.replace(/[^a-zA-Z0-9]/g, '_')})`}
                                dot={false}
                                isAnimationActive={false}
                            />
                        ))}
                    </AreaChart>
                </ResponsiveContainer>
            </div>

            {/* ── Legend (right side on desktop, below on mobile) ── */}
            <div className={styles.legend}>
                {seriesNames.map((name: string) => (
                    <div
                        key={name}
                        className={`${styles.legendItem} ${hiddenSeries.has(name) ? styles.legendItemDimmed : ''}`}
                        onClick={() => onToggleSeries(name)}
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
    const { chartData, talkerNames, colorMap, nameMap, ipMap, iconMap, totalByKey } = useMemo(() => {
        if (!data || data.points.length === 0)
            return { chartData: [], talkerNames: [] as string[], colorMap: {} as Record<string, string>, nameMap: {} as Record<string, string>, ipMap: {} as Record<string, string>, iconMap: {} as Record<string, string>, totalByKey: {} as Record<string, number> };

        const nm: Record<string, string> = {};
        const im: Record<string, string> = {};
        const icm: Record<string, string> = {};
        const allKeys: string[] = [];
        const totals: Record<string, number> = {};
        for (const t of data.talkers) {
            // Backend now sends canonical key (hostname) as series name
            const key = t.hostname || t.ip;
            nm[key] = t.hostname || t.ip;
            im[key] = t.ip;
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
        im['Other'] = '';
        icm['Other'] = 'unknown';
        totals['Other'] = 0;

        const rows = data.points.map(pt => {
            const row: Record<string, string | number> = {
                time: formatTime(pt.timestamp, hours),
                _ts: pt.timestamp,
            };
            for (const n of names) row[n] = 0;
            for (const s of pt.series) {
                if (names.includes(s.name)) {
                    row[s.name] = s.txBytes + s.rxBytes;
                }
            }
            return row;
        });

        return { chartData: rows, talkerNames: names, colorMap: colors, nameMap: nm, ipMap: im, iconMap: icm, totalByKey: totals };
    }, [data, hours]);

    if (!data || chartData.length < 2) {
        return <div className={styles.noData}>Waiting for traffic data…</div>;
    }

    const visibleSeries = talkerNames.filter((n: string) => !hiddenSeries.has(n));

    return (
        <div className={styles.chartLayout}>
            <div className={styles.chartWrap}>
                <ResponsiveContainer width="100%" height={240}>
                    <AreaChart data={chartData} margin={{ left: 0, right: 8, top: 8, bottom: 0 }}>
                        <defs>
                            {visibleSeries.map(k => (
                                <linearGradient key={k} id={`tk-${k.replace(/[^a-zA-Z0-9]/g, '_')}`} x1="0" y1="0" x2="0" y2="1">
                                    <stop offset="0%" stopColor={colorMap[k]} stopOpacity={0.3} />
                                    <stop offset="100%" stopColor={colorMap[k]} stopOpacity={0.03} />
                                </linearGradient>
                            ))}
                        </defs>
                        <CartesianGrid
                            horizontal
                            vertical={false}
                            stroke="var(--border-subtle)"
                            strokeDasharray="none"
                        />
                        <XAxis
                            dataKey="time"
                            stroke="none"
                            fontSize={10}
                            tick={{ fill: '#6b7280' }}
                            tickLine={false}
                            axisLine={{ stroke: 'var(--border-default)' }}
                            interval="preserveStartEnd"
                            minTickGap={80}
                            dy={6}
                        />
                        <YAxis
                            type="number"
                            domain={[0, (max: number) => Math.max(max * 1.15, 128)]}
                            width={52}
                            tickFormatter={(v: number) => formatBitsPerSec(v)}
                            stroke="none"
                            fontSize={10}
                            tick={{ fill: '#6b7280' }}
                            axisLine={false}
                            tickLine={false}
                            tickCount={4}
                        />
                        <Tooltip
                            content={<CustomTooltip colorMap={colorMap} nameMap={nameMap} />}
                            cursor={{ stroke: 'var(--border-default)', strokeWidth: 1 }}
                            isAnimationActive={false}
                        />
                        {visibleSeries.map(k => (
                            <Area
                                key={k}
                                type="monotone"
                                dataKey={k}
                                stackId="1"
                                stroke={colorMap[k]}
                                strokeWidth={1.5}
                                fill={`url(#tk-${k.replace(/[^a-zA-Z0-9]/g, '_')})`}
                                dot={false}
                                isAnimationActive={false}
                            />
                        ))}
                    </AreaChart>
                </ResponsiveContainer>
            </div>

            {/* ── Legend ── */}
            <div className={styles.legend}>
                {talkerNames.map(key => (
                    <div
                        key={key}
                        className={`${styles.legendItem} ${hiddenSeries.has(key) ? styles.legendItemDimmed : ''}`}
                        onClick={() => onToggleSeries(key)}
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
