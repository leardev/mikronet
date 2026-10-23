import { useState, useMemo } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api, type DashboardLatencyDto, type DeviceDto } from '../api';
import { StatCard, Card, StatusBadge, EmptyState, SourceBadge, formatDeviceType, DeviceTypeIcon, SkeletonStatRow, SkeletonTable, SkeletonChart, LiveNumber } from '../components/ui';
import { formatBitsPerSec, formatUptime, formatLatency } from '../utils';
import { mdiServer, mdiArrowDown, mdiArrowUp, mdiViewDashboard } from '@mdi/js';
import { MdiIcon } from '../components/MdiIcon';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { TargetIcon } from '../components/TargetIcons';
import { FirmwareCard } from '../components/FirmwareCard';
import { LineChart, Line, ResponsiveContainer, XAxis, YAxis, Tooltip, CartesianGrid } from 'recharts';
import { useLiveWindow } from '../hooks/useLive';
import { TimeRangeSelector, useTimeRange, pollIntervalFor } from '../components/TimeRangeSelector';
import { SortableHeader } from '../components/SortableHeader';
import styles from './DashboardPage.module.css';

type DashDevSortKey = 'status' | 'name' | 'source' | 'type' | 'host' | 'model' | 'uptime';
type SortDir = 'asc' | 'desc';

function getDashDevSort(d: DeviceDto, key: DashDevSortKey): string | number {
  switch (key) {
    case 'status': return d.status;
    case 'name': return d.name.toLowerCase();
    case 'source': return d.source;
    case 'type': return d.deviceType;
    case 'host': return d.host;
    case 'model': return (d.model ?? '').toLowerCase();
    case 'uptime': return d.uptimeSeconds ?? -1;
    default: return 0;
  }
}

export function DashboardPage() {
  const [hours, setHours] = useTimeRange();
  const { data, isLoading } = useQuery({ queryKey: ['dashboard'], queryFn: api.getDashboard, refetchInterval: 5_000 });

  const header = (
    <PageHeader title="Dashboard" icon={mdiViewDashboard} subtitle="Network overview">
      <RefreshButton />
    </PageHeader>
  );

  if (isLoading) return (
    <div className={styles.page}>
      {header}
      <SkeletonStatRow count={6} />
      <Card title="ISP Information"><SkeletonChart height={80} /></Card>
      <Card title="Latency"><SkeletonChart height={160} /></Card>
      <Card title="Devices"><SkeletonTable cols={7} rows={4} /></Card>
    </div>
  );
  if (!data) return (
    <div className={styles.page}>
      {header}
      <EmptyState icon={<MdiIcon path={mdiServer} size={24} />} title="No data" description="Connect a device to get started." />
    </div>
  );

  return (
    <div className={styles.page}>
      {header}
      <div className={styles.stats}>
        <StatCard label="Devices" value={data.totalDevices} />
        <StatCard label="Online" value={data.onlineDevices} />
        <StatCard label="Clients" value={<LiveNumber value={data.totalClients} />} />
        <StatCard label="Download" value={
          <span className={styles.download}><MdiIcon path={mdiArrowDown} size={14} /><LiveNumber value={data.totalThroughputRx} format={formatBitsPerSec} /></span>
        } />
        <StatCard label="Upload" value={
          <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={14} /><LiveNumber value={data.totalThroughputTx} format={formatBitsPerSec} /></span>
        } />
        <StatCard label="Alerts" value={data.alertCount} />
      </div>

      {data.wanInfo && (
        <Card title="ISP Information">
          <div className={styles.wanGrid}>
            <div className={styles.wanItem}>
              <span className={styles.wanLabel}>ISP</span>
              <span>{data.wanInfo.ispName ?? '—'}</span>
            </div>
            <div className={styles.wanItem}>
              <span className={styles.wanLabel}>WAN IPv4</span>
              <span className="mono">{data.wanInfo.ipAddress ?? '—'}</span>
            </div>
            <div className={styles.wanItem}>
              <span className={styles.wanLabel}>WAN IPv6</span>
              <span className="mono">{data.wanInfo.ipv6Address ?? '—'}</span>
            </div>
            {(data.wanInfo.publicIpv4 || data.wanInfo.publicIpv6) && (
              <div className={styles.wanItem}>
                <span className={styles.wanLabel}>Public IP</span>
                <span className="mono">{[data.wanInfo.publicIpv4, data.wanInfo.publicIpv6].filter(Boolean).join(', ')}</span>
              </div>
            )}
            <div className={styles.wanItem}>
              <span className={styles.wanLabel}>Gateway</span>
              <span className="mono">{[data.wanInfo.gateway, data.wanInfo.ipv6Gateway].filter(Boolean).join(', ') || '—'}</span>
            </div>
            <div className={styles.wanItem}>
              <span className={styles.wanLabel}>DNS</span>
              <span className="mono">{[data.wanInfo.dns1, data.wanInfo.dns2, data.wanInfo.dns3, data.wanInfo.dns4].filter(Boolean).join(', ') || '—'}</span>
            </div>
            <div className={styles.wanItem}>
              <span className={styles.wanLabel}>Uptime</span>
              <span>{formatUptime(data.wanInfo.uptimeSeconds)}</span>
            </div>
          </div>
        </Card>
      )}

      {data.latency.length > 0 && (
        <Card title="Latency" actions={<TimeRangeSelector value={hours} onChange={setHours} />}>
          <div className={styles.latencyGrid}>
            {data.latency.map((l) => (
              <LatencyCard key={l.id} target={l} hours={hours} />
            ))}
          </div>
        </Card>
      )}

      <FirmwareCard />

      <Card title="Devices">
        {data.devices.length === 0 ? (
          <EmptyState icon={<MdiIcon path={mdiServer} size={24} />} title="No devices" description="Add a Mikrotik device to get started." />
        ) : (
          <DeviceTable devices={data.devices} />
        )}
      </Card>
    </div>
  );
}

/* ---- Latency ---- */

function formatClock(t: number): string {
  return new Date(t).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
}

const LATENCY_COLORS: Record<string, string> = {
  google: '#4285f4',
  cloudflare: '#f48120',
  facebook: '#1877f2',
};

function getLatencyColor(label: string, host: string): string {
  const key = `${label} ${host}`.toLowerCase();
  if (key.includes('google') || host === '8.8.8.8' || host === '8.8.4.4') return LATENCY_COLORS.google;
  if (key.includes('cloudflare') || host === '1.1.1.1' || host === '1.0.0.1') return LATENCY_COLORS.cloudflare;
  if (key.includes('facebook') || key.includes('meta')) return LATENCY_COLORS.facebook;
  return '#006fff';
}

function LatencyCard({ target, hours }: { target: DashboardLatencyDto; hours: number }) {
  const color = getLatencyColor(target.label, target.host);

  const { data } = useQuery({
    queryKey: ['latency-detail', target.id, hours],
    queryFn: () => api.getLatencyDetail(target.id, hours),
    refetchInterval: pollIntervalFor(hours),
  });

  // One poll plus one ~5.5 s measurement interval behind now
  const [windowStart, windowEnd] = useLiveWindow(hours * 3_600_000, pollIntervalFor(hours) + 6_000);

  const chartData = useMemo(() =>
    data?.measurements.map((m) => ({
      t: Date.parse(m.timestamp),
      ms: m.latencyMs ?? 0,
    })) ?? []
    , [data]);

  return (
    <div className={styles.latencyItem}>
      <div className={styles.latencyTop}>
        <span className={styles.latencyIcon} style={{ color }}>
          <TargetIcon label={target.label} host={target.host} size={20} />
        </span>
        <div className={styles.latencyInfo}>
          <span className={styles.latencyLabel}>{target.label}</span>
          <span className={styles.latencyHost}>{target.host}</span>
        </div>
        <span className={`${styles.latencyValue} ${target.latencyMs === null ? styles.latencyTimeout : ''}`}>
          {formatLatency(target.latencyMs)}
        </span>
      </div>
      {chartData.length > 2 && (
        <div className={styles.latencyChart}>
          <ResponsiveContainer width="100%" height={80}>
            <LineChart data={chartData} margin={{ left: 4, right: 4, top: 4, bottom: 4 }}>
              <CartesianGrid horizontal={true} vertical={false} stroke="var(--chart-grid)" strokeDasharray="3 3" />
              <XAxis dataKey="t" type="number" scale="time" domain={[windowStart, windowEnd]} allowDataOverflow hide />
              <YAxis
                type="number"
                domain={[0, (max: number) => Math.ceil(max * 1.1)]}
                width={32}
                tickFormatter={(v: number) => `${Math.round(v)}`}
                stroke="none"
                fontSize={9}
                tick={{ fill: 'var(--chart-axis-tick)' }}
                axisLine={false}
                tickLine={false}
                tickCount={5}
              />
              <Tooltip
                contentStyle={{ background: 'var(--chart-tooltip-bg)', border: '1px solid var(--chart-tooltip-border)', borderRadius: 6, fontSize: 12, color: 'var(--chart-tooltip-text)', padding: '4px 8px' }}
                labelFormatter={(t) => formatClock(Number(t))}
                labelStyle={{ color: 'var(--chart-axis-tick)', fontSize: 10 }}
                formatter={(value) => [`${Number(value).toFixed(1)} ms`, 'Latency']}
                isAnimationActive={false}
              />
              <Line type="monotone" dataKey="ms" stroke={color} strokeWidth={1.5} dot={false} activeDot={{ r: 3, fill: color }} isAnimationActive={false} />
            </LineChart>
          </ResponsiveContainer>
        </div>
      )}
    </div>
  );
}

function DeviceTable({ devices }: { devices: DeviceDto[] }) {
  const [sortKey, setSortKey] = useState<DashDevSortKey>('name');
  const [sortDir, setSortDir] = useState<SortDir>('asc');

  const sorted = useMemo(() => {
    return [...devices].sort((a, b) => {
      const av = getDashDevSort(a, sortKey);
      const bv = getDashDevSort(b, sortKey);
      let cmp = 0;
      if (typeof av === 'number' && typeof bv === 'number') cmp = av - bv;
      else cmp = String(av).localeCompare(String(bv));
      return sortDir === 'asc' ? cmp : -cmp;
    });
  }, [devices, sortKey, sortDir]);

  function toggleSort(key: DashDevSortKey) {
    if (sortKey === key) setSortDir(d => d === 'asc' ? 'desc' : 'asc');
    else { setSortKey(key); setSortDir('asc'); }
  }

  return (
    <div className={styles.tableWrap}>
      <table className={styles.table}>
        <colgroup>
          <col style={{ width: '8%' }} />
          <col />
          <col style={{ width: '10%' }} />
          <col style={{ width: '14%' }} />
          <col style={{ width: '14%' }} />
          <col style={{ width: '14%' }} />
          <col style={{ width: '10%' }} />
        </colgroup>
        <thead>
          <tr>
            <SortableHeader label="Status" sortId="status" sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} />
            <SortableHeader label="Name" sortId="name" sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} />
            <SortableHeader label="Source" sortId="source" sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} />
            <SortableHeader label="Type" sortId="type" sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} />
            <SortableHeader label="IP Address" sortId="host" sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} />
            <SortableHeader label="Model" sortId="model" sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} />
            <SortableHeader label="Uptime" sortId="uptime" sortKey={sortKey} sortDir={sortDir} onToggleSort={toggleSort} />
          </tr>
        </thead>
        <tbody>
          {sorted.map((d, i) => (
            <tr key={d.id !== '00000000-0000-0000-0000-000000000000' ? d.id : `unifi-${i}`}>
              <td><StatusBadge status={d.status} /></td>
              <td className={styles.deviceName} title={d.name}><DeviceTypeIcon deviceType={d.deviceType} size={14} className={styles.deviceIcon} />{d.name}</td>
              <td><SourceBadge source={d.source} /></td>
              <td title={formatDeviceType(d.deviceType)}>{formatDeviceType(d.deviceType)}</td>
              <td className="mono" title={d.host}>{d.host}</td>
              <td title={d.model ?? ''}>{d.model ?? '—'}</td>
              <td>{formatUptime(d.uptimeSeconds)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
