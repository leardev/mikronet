import { useMemo, type ReactNode } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api, type DashboardLatencyDto, type DeviceDto } from '../api';
import { LIVE_FALLBACK_MS } from '../liveEvents';
import { StatCard, Card, StatusBadge, EmptyState, formatDeviceType, DeviceTypeIcon, SkeletonStatRow, SkeletonChart, LiveNumber, LoadError } from '../components/ui';
import { formatBitsPerSec, formatClock, formatUptime, formatLatency, compareSortValues } from '../utils';
import { mdiServer, mdiArrowDown, mdiArrowUp, mdiViewDashboard } from '@mdi/js';
import { MdiIcon } from '../components/MdiIcon';
import { PageHeader } from '../components/PageHeader';
import { RefreshButton } from '../components/RefreshButton';
import { TargetIcon, targetColor } from '../components/TargetIcons';
import { FirmwareCard } from '../components/FirmwareCard';
import { LineChart, ComposedChart, Area, Line, ResponsiveContainer, XAxis, YAxis, Tooltip, CartesianGrid } from 'recharts';
import { useLiveWindow } from '../hooks/useLive';
import { TimeRangeSelector, useTimeRange, pollIntervalFor } from '../components/TimeRangeSelector';
import { Link, useNavigate } from 'react-router';
import { useIsMobile } from '../hooks/useIsMobile';
import { MobileList, MobileListRow, Facts } from '../components/MobileList';
import styles from './DashboardPage.module.css';
import { ConfigMarkerLegend, useConfigChangeMarkers } from '../components/ConfigChanges';
import { DeviceIssuesCard } from '../components/DeviceIssuesCard';

export function DashboardPage() {
  const isMobile = useIsMobile();
  const [hours, setHours] = useTimeRange();
  const { data, isLoading, error, refetch } = useQuery({ queryKey: ['dashboard'], queryFn: api.getDashboard, refetchInterval: LIVE_FALLBACK_MS });

  const configMarkers = useConfigChangeMarkers(hours);

  const header = (
    <PageHeader title="Dashboard" icon={mdiViewDashboard} subtitle="Network overview">
      <RefreshButton />
    </PageHeader>
  );

  if (isLoading) return (
    <div className={styles.page}>
      {header}
      <SkeletonStatRow count={6} className={`${styles.stats} stat-strip`} />
      {/* The loaded page's sections, in its order. Device Issues, Latency and ISP Information aren't there on
          every setup (no RouterOS device, no targets, no WAN): their skeletons are kept, but short, so the
          common case jumps little and the full case doesn't jump down */}
      <Card title="Device Issues"><SkeletonChart height={80} /></Card>
      <Card title="Devices"><SkeletonChart height={140} /></Card>
      <div className={styles.columns}>
        <div className={styles.mainColumn}><Card title="Latency"><SkeletonChart height={220} /></Card></div>
        <div className={styles.sideColumn}><Card title="ISP Information"><SkeletonChart height={160} /></Card></div>
      </div>
    </div>
  );
  if (!data) return (
    <div className={styles.page}>
      {header}
      {error
        ? <LoadError what="the dashboard" error={error} onRetry={() => void refetch()} />
        : <EmptyState icon={<MdiIcon path={mdiServer} size={24} />} title="No data" description="Connect a device to get started." />}
    </div>
  );

  const latencyCard = data.latency.length > 0 && (
    <Card title="Latency" actions={<TimeRangeSelector value={hours} onChange={setHours} />}>
      <div className={styles.latencyGrid}>
        {data.latency.map((l) => (
          <LatencyCard key={l.id} target={l} hours={hours} compact={isMobile} markers={configMarkers} />
        ))}
      </div>
      {!isMobile && <ConfigMarkerLegend count={configMarkers.length} />}
    </Card>
  );

  const devicesCard = (
    <Card title="Devices" actions={<Link to="/devices" className={styles.cardLink}>All devices</Link>}>
      {data.devices.length === 0 ? (
        <EmptyState icon={<MdiIcon path={mdiServer} size={24} />} title="No devices" description="Add a Mikrotik device to get started." />
      ) : isMobile ? (
        <DeviceList devices={data.devices} />
      ) : (
        <DeviceStatusStrip devices={data.devices} />
      )}
    </Card>
  );

  const ispCard = data.wanInfo && (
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
  );

  const down = data.devices.filter(d => d.status !== 'Online');

  return (
    <div className={styles.page}>
      {header}
      <div className={`${styles.stats} stat-strip`}>
        <StatCard label="Devices" value={data.totalDevices} to="/devices" />
        <StatCard
          label="Online"
          value={<>{data.onlineDevices}<span className={styles.statOf}> / {data.totalDevices}</span></>}
          hint={down.length > 0 ? `${down.map(d => d.name).join(', ')} down` : 'All devices up'}
          to={down.length > 0 ? '/devices?filter=offline' : '/devices'}
        />
        <StatCard label="Clients" value={<LiveNumber value={data.totalClients} />} to="/clients" />
        <StatCard label="Download" to="/traffic" value={
          <span className={styles.download}><MdiIcon path={mdiArrowDown} size={14} /><LiveNumber value={data.totalThroughputRx} format={formatBitsPerSec} /></span>
        } />
        <StatCard label="Upload" to="/traffic" value={
          <span className={styles.upload}><MdiIcon path={mdiArrowUp} size={14} /><LiveNumber value={data.totalThroughputTx} format={formatBitsPerSec} /></span>
        } />
        {/* The backend counts devices that are offline or in error */}
        <StatCard
          label="Offline or error"
          value={<span className={data.alertCount > 0 ? styles.alertValue : undefined}>{data.alertCount}</span>}
          to={data.alertCount > 0 ? '/devices?filter=offline' : undefined}
        />
      </div>

      {/* What needs attention first, then device status; reference information last */}
      <DeviceIssuesCard />
      {isMobile ? <>
        {devicesCard}
        {latencyCard}
        {ispCard}
        <FirmwareCard />
      </> : <>
        {devicesCard}
        <div className={styles.columns}>
          <div className={styles.mainColumn}>{latencyCard}</div>
          <div className={styles.sideColumn}>
            {ispCard}
            <FirmwareCard />
          </div>
        </div>
      </>}
    </div>
  );
}

/* ---- Latency ---- */

/** One latency target. `compact` (phones) is a single row: name, a small sparkline, current value. */
function LatencyCard({ target, hours, compact, markers }: { target: DashboardLatencyDto; hours: number; compact?: boolean; markers?: ReactNode }) {
  const color = targetColor(target);

  const { data } = useQuery({
    queryKey: ['latency-detail', target.id, hours],
    queryFn: () => api.getLatencyDetail(target.id, hours),
    refetchInterval: pollIntervalFor(hours),
  });

  // One poll plus one ~5.5 s measurement interval behind now
  const [windowStart, windowEnd] = useLiveWindow(hours * 3_600_000, pollIntervalFor(hours) + 6_000);

  // Each point is a time slot: the line is its average, the faint band reaches up to its highest ping
  const chartData = useMemo(() =>
    data?.measurements.map((m) => ({
      t: Date.parse(m.timestamp),
      // A slot where every ping timed out has no latency: the line breaks there instead of dropping to 0
      ms: m.latencyMs,
      peak: m.latencyMs === null ? null : [m.latencyMs, m.maxLatencyMs ?? m.latencyMs],
    })) ?? []
    , [data]);

  // Typical and worst-case latency over the range, from every answered ping
  const spread = data && data.medianMs !== null && data.p95Ms !== null ? { median: data.medianMs, p95: data.p95Ms } : null;

  if (compact) {
    return (
      <div className={styles.latencyRow}>
        <span className={styles.latencyIconSmall}>
          <TargetIcon target={target} size={16} />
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
        <span className={styles.latencyIcon}>
          <TargetIcon target={target} size={20} />
        </span>
        <div className={styles.latencyInfo}>
          <span className={styles.latencyLabel}>{target.label}</span>
          <span className={styles.latencyHost}>{target.host}</span>
        </div>
        <span className={`${styles.latencyValue} ${target.latencyMs === null ? styles.latencyTimeout : ''}`}>
          {formatLatency(target.latencyMs)}
        </span>
      </div>
      {spread && (
        <div className={styles.latencySpread}>
          <span>median <strong>{formatLatency(spread.median)}</strong></span>
          <span>p95 <strong>{formatLatency(spread.p95)}</strong></span>
        </div>
      )}
      {chartData.length > 2 && (
        <div className={styles.latencyChart} title="Line: average latency. Shaded: highest ping in each time slot.">
          <ResponsiveContainer width="100%" height={80}>
            <ComposedChart data={chartData} margin={{ left: 4, right: 4, top: 4, bottom: 4 }}>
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
                formatter={(value, name) => name === 'peak'
                  ? [`${Number((value as number[])[1]).toFixed(1)} ms`, 'Highest']
                  : [`${Number(value).toFixed(1)} ms`, 'Average']}
                itemSorter={(item) => (item.dataKey === 'ms' ? 0 : 1)}
                isAnimationActive={false}
              />
              {markers}
              <Area type="monotone" dataKey="peak" stroke="none" fill={color} fillOpacity={0.18} activeDot={false} isAnimationActive={false} />
              <Line type="monotone" dataKey="ms" stroke={color} strokeWidth={1.5} dot={false} activeDot={{ r: 3, fill: color }} isAnimationActive={false} />
            </ComposedChart>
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

/** Desktop: one tile per device — status, name, address, uptime — linking to the device. */
function DeviceStatusStrip({ devices }: { devices: DeviceDto[] }) {
  const sorted = useMemo(() => [...devices].sort((a, b) =>
    // Problems first, then by name
    Number(a.status === 'Online') - Number(b.status === 'Online') || a.name.localeCompare(b.name)), [devices]);
  return (
    <div className={styles.deviceStrip}>
      {sorted.map((d, i) => {
        const body = <>
          <span className={styles.deviceTileTop}>
            <DeviceTypeIcon deviceType={d.deviceType} size={16} className={styles.deviceIcon} />
            <span className={styles.deviceTileName}>{d.name}</span>
            <StatusBadge status={d.status} />
          </span>
          <span className={styles.deviceTileMeta}>
            <span className="mono">{d.host}</span>
            {d.uptimeSeconds != null && <span>up {formatUptime(d.uptimeSeconds)}</span>}
          </span>
        </>;
        const key = d.id !== '00000000-0000-0000-0000-000000000000' ? d.id : `unifi-${i}`;
        return d.source === 'UniFi'
          ? <div key={key} className={styles.deviceTile} title={formatDeviceType(d.deviceType)}>{body}</div>
          : <Link key={key} to={`/devices/${d.id}`} className={`${styles.deviceTile} ${styles.deviceTileLink}`} title={formatDeviceType(d.deviceType)}>{body}</Link>;
      })}
    </div>
  );
}
