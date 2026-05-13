import { useState, useMemo } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api } from '../api';
import { formatBitsPerSec } from '../utils';
import { ResponsiveContainer, XAxis, YAxis, Tooltip, CartesianGrid, Area, AreaChart } from 'recharts';
import styles from './ClientTrafficGraph.module.css';

const DOWNLOAD_COLOR = '#4da6ff';
const UPLOAD_COLOR = '#a78bfa';

const RANGES = [
    { label: '5m', hours: 5 / 60 },
    { label: '30m', hours: 0.5 },
    { label: '1h', hours: 1 },
    { label: '6h', hours: 6 },
    { label: '24h', hours: 24 },
] as const;

interface Props {
    clientId: number;
}

function formatTime(timestamp: string): string {
    const d = new Date(timestamp);
    return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
}

export function ClientTrafficGraph({ clientId }: Props) {
    const [rangeIdx, setRangeIdx] = useState(2); // default 1h
    const range = RANGES[rangeIdx];

    const { data: points } = useQuery({
        queryKey: ['client-timeseries', clientId, range.hours],
        queryFn: () => api.getClientTrafficTimeSeries(clientId, range.hours),
        refetchInterval: 5_000,
    });

    const chartData = useMemo(() => {
        if (!points || points.length === 0) return [];
        return points.map((p) => ({
            time: formatTime(p.timestamp),
            download: p.rxBytesPerSec,
            upload: p.txBytesPerSec,
        }));
    }, [points]);

    const currentDown = chartData.length > 0 ? chartData[chartData.length - 1].download : 0;
    const currentUp = chartData.length > 0 ? chartData[chartData.length - 1].upload : 0;

    return (
        <div className={styles.graphWrap}>
            <div className={styles.graphHeader}>
                <span className={styles.graphTitle}>Throughput</span>
                <div className={styles.graphControls}>
                    {RANGES.map((r, i) => (
                        <button
                            key={r.label}
                            className={`${styles.rangeBtn} ${i === rangeIdx ? styles.rangeBtnActive : ''}`}
                            onClick={() => setRangeIdx(i)}
                        >
                            {r.label}
                        </button>
                    ))}
                </div>
            </div>
            <div className={styles.legend}>
                <div className={styles.legendItem}>
                    <span className={styles.legendDot} style={{ background: DOWNLOAD_COLOR }} />
                    Down
                    <span className={styles.legendValue}>{formatBitsPerSec(currentDown)}</span>
                </div>
                <div className={styles.legendItem}>
                    <span className={styles.legendDot} style={{ background: UPLOAD_COLOR }} />
                    Up
                    <span className={styles.legendValue}>{formatBitsPerSec(currentUp)}</span>
                </div>
            </div>
            {chartData.length < 2 ? (
                <div className={styles.noData}>Waiting for traffic data…</div>
            ) : (
                <ResponsiveContainer width="100%" height={120}>
                    <AreaChart data={chartData} margin={{ left: 0, right: 4, top: 4, bottom: 4 }}>
                        <defs>
                            <linearGradient id={`dlGrad-c${clientId}`} x1="0" y1="0" x2="0" y2="1">
                                <stop offset="0%" stopColor={DOWNLOAD_COLOR} stopOpacity={0.2} />
                                <stop offset="100%" stopColor={DOWNLOAD_COLOR} stopOpacity={0} />
                            </linearGradient>
                            <linearGradient id={`ulGrad-c${clientId}`} x1="0" y1="0" x2="0" y2="1">
                                <stop offset="0%" stopColor={UPLOAD_COLOR} stopOpacity={0.15} />
                                <stop offset="100%" stopColor={UPLOAD_COLOR} stopOpacity={0} />
                            </linearGradient>
                        </defs>
                        <CartesianGrid
                            horizontal={true}
                            vertical={false}
                            stroke="var(--chart-grid)"
                            strokeDasharray="3 3"
                        />
                        <XAxis
                            dataKey="time"
                            stroke="none"
                            fontSize={9}
                            tick={{ fill: 'var(--chart-axis-tick)' }}
                            tickLine={false}
                            axisLine={false}
                            interval="preserveStartEnd"
                            minTickGap={60}
                        />
                        <YAxis
                            type="number"
                            domain={[0, (max: number) => Math.max(max * 1.1, 128)]}
                            width={48}
                            tickFormatter={(v: number) => formatBitsPerSec(v)}
                            stroke="none"
                            fontSize={9}
                            tick={{ fill: 'var(--chart-axis-tick)' }}
                            axisLine={false}
                            tickLine={false}
                            tickCount={4}
                        />
                        <Tooltip
                            contentStyle={{
                                background: 'var(--chart-tooltip-bg)',
                                border: '1px solid var(--chart-tooltip-border)',
                                borderRadius: 6,
                                fontSize: 12,
                                color: 'var(--chart-tooltip-text)',
                                padding: '6px 10px',
                            }}
                            labelStyle={{ color: 'var(--chart-axis-tick)', fontSize: 10, marginBottom: 2 }}
                            formatter={(value, name) => [
                                formatBitsPerSec(Number(value)),
                                name === 'download' ? 'Download' : 'Upload',
                            ]}
                            isAnimationActive={false}
                        />
                        <Area
                            type="monotone"
                            dataKey="download"
                            stroke={DOWNLOAD_COLOR}
                            strokeWidth={1.5}
                            fill={`url(#dlGrad-c${clientId})`}
                            dot={false}
                            activeDot={{ r: 3, fill: DOWNLOAD_COLOR }}
                            isAnimationActive={false}
                        />
                        <Area
                            type="monotone"
                            dataKey="upload"
                            stroke={UPLOAD_COLOR}
                            strokeWidth={1.5}
                            fill={`url(#ulGrad-c${clientId})`}
                            dot={false}
                            activeDot={{ r: 3, fill: UPLOAD_COLOR }}
                            isAnimationActive={false}
                        />
                    </AreaChart>
                </ResponsiveContainer>
            )}
        </div>
    );
}
