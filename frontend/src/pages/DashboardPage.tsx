import { useState, useMemo } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api, type DashboardLatencyDto, type DeviceDto } from '../api';
import { StatCard, Card, StatusBadge, EmptyState, SourceBadge, formatDeviceType, DeviceTypeIcon, SkeletonStatRow, SkeletonTable, SkeletonChart, LiveNumber } from '../components/ui';
import { formatBitsPerSec, formatClock, formatUptime, formatLatency, compareSortValues } from '../utils';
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
import { Link, useNavigate } from 'react-router';
import { useIsMobile } from '../hooks/useIsMobile';
import { MobileList, MobileListRow, Facts } from '../components/MobileList';
import styles from './DashboardPage.module.css';
import { DeviceIssuesCard } from '../components/DeviceIssuesCard';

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
  const isMobile = useIsMobile();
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

  const latencyCard = data.latency.length > 0 && (
    <Card title="Latency" actions={<TimeRangeSelector value={hours} onChange={setHours} />}>
      <div className={styles.latencyGrid}>
        {data.latency.map((l) => (
          <LatencyCard key={l.id} target={l} hours={hours} compact={isMobile} />
        ))}
      </div>
    </Card>
  );

  const devicesCard = (
    <Card title="Devices">
      {data.devices.length === 0 ? (
        <EmptyState icon={<MdiIcon path={mdiServer} size={24} />} title="No devices" description="Add a Mikrotik device to get started." />
      ) : isMobile ? (
        <DeviceList devices={data.devices} />
      ) : (
        <DeviceTable devices={data.devices} />
      )}
    </Card>
  );

  return (
    <div className={styles.page}>
      {header}
      <div className={`${styles.stats} stat-strip`}>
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

      {/* Phones: what needs attention first, then device status; reference information last */}
      {isMobile && <>
        <DeviceIssuesCard />
        {devicesCard}
        {latencyCard}
      </>}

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

      {!isMobile && latencyCard}

      <FirmwareCard />
      {!isMobile && <>
        <DeviceIssuesCard />
        {devicesCard}
      </>}
    </div>
  );
}

/* ---- Latency ---- */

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

/** One latency target. `compact` (phones) is a single row: name, a small sparkline, current value. */
function LatencyCard({ target, hours, compact }: { target: DashboardLatencyDto; hours: number; compact?: boolean }) {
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

  if (compact) {
    return (
      <div className={styles.latencyRow}>
        <span className={styles.latencyIconSmall} style={{ color }}>
          <TargetIcon label={target.label} host={target.host} size={16} />
        </span>
        <div className={styles.latencyInfo}>
          <span className={styles.latencyLabel}>{target.label}</span>
          <span className={styles.latencyHost}>{target.host}</span>
        </div>
        <div className={styles.latencySpark} aria-hidden="true">
          {chartData.length > 2 && (
            <ResponsiveContainer width="100%" height={28}>
              <LineChart data={chartData} margin={{ left: 0, right: 0, top: 2, bottom: 2 }}>
                <XAxis dataKey="t" type="number" scale="time" domain={[windowStart, windowEnd]} allowDataOverflow hide />
                <YAxis type="number" domain={[0, 'dataMax']} hide />
                <Line type="monotone" dataKey="ms" stroke={color} strokeWidth={1.5} dot={false} isAnimationActive={false} />
              </LineChart>
            </ResponsiveContainer>
          )}
        </div>
        <span className={`${styles.latencyValueSmall} ${target.latencyMs === null ? styles.latencyTimeout : ''}`}>
          {formatLatency(target.latencyMs)}
        </span>
      </div>
    );
  }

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

/** Mobile: devices as list rows, sorted by name; tapping a RouterOS device opens it. */
function DeviceList({ devices }: { devices: DeviceDto[] }) {
  const navigate = useNavigate();
  const sorted = useMemo(() => [...devices].sort((a, b) => compareSortValues(a.name.toLowerCase(), b.name.toLowerCase(), 'asc')), [devices]);
  return (
    <MobileList label="Devices">
      {sorted.map((d, i) => (
        <MobileListRow
          key={d.id !== '00000000-0000-0000-0000-000000000000' ? d.id : `unifi-${i}`}
          onClick={d.source === 'UniFi' ? undefined : () => navigate(`/devices/${d.id}`)}
          leading={<DeviceTypeIcon deviceType={d.deviceType} size={20} />}
          title={d.name}
          subtitle={<Facts items={[d.host, d.model ?? formatDeviceType(d.deviceType)]} />}
          value={<StatusBadge status={d.status} />}
          subValue={d.uptimeSeconds != null ? formatUptime(d.uptimeSeconds) : undefined}
        />
      ))}
    </MobileList>
  );
}

function DeviceTable({ devices }: { devices: DeviceDto[] }) {
  const [sortKey, setSortKey] = useState<DashDevSortKey>('name');
  const [sortDir, setSortDir] = useState<SortDir>('asc');

  const sorted = useMemo(() => {
    return [...devices].sort((a, b) => {
      const av = getDashDevSort(a, sortKey);
      const bv = getDashDevSort(b, sortKey);
      return compareSortValues(av, bv, sortDir);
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
              <td className={styles.deviceName} title={d.name}><DeviceTypeIcon deviceType={d.deviceType} size={14} className={styles.deviceIcon} />{d.source === 'UniFi' ? d.name : <Link to={`/devices/${d.id}`} className={styles.deviceLink}>{d.name}</Link>}</td>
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
