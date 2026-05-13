import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api } from '../api';
import { Card, EmptyState, SkeletonChart } from '../components/ui';
import { TimeRangeSelector, DEFAULT_HOURS } from '../components/TimeRangeSelector';
import { formatLatency } from '../utils';
import { MdiIcon } from '../components/MdiIcon';
import { mdiClock } from '@mdi/js';
import { LineChart, Line, XAxis, YAxis, Tooltip, ResponsiveContainer } from 'recharts';
import { ExportButton } from '../components/ExportButton';
import { PageHeader } from '../components/PageHeader';
import styles from './LatencyPage.module.css';

const COLORS = ['#006fff', '#00b373', '#f5a623', '#f03d3d', '#00b4d8'];

export function LatencyPage() {
  const { data: hosts, isLoading } = useQuery({ queryKey: ['latency-hosts'], queryFn: api.getLatencyHosts, refetchInterval: 5_000 });
  const [hours, setHours] = useState(DEFAULT_HOURS);

  return (
    <div className={styles.page}>
      <PageHeader title="Latency Monitor">
        <ExportButton csvUrl={api.exportLatencyCsv(hours)} />
        <TimeRangeSelector value={hours} onChange={setHours} />
      </PageHeader>

      {isLoading ? (
        <div className={styles.grid}>
          {Array.from({ length: 4 }, (_, i) => (
            <Card key={i}><SkeletonChart height={160} /></Card>
          ))}
        </div>
      ) : !hosts || hosts.length === 0 ? (
        <Card>
          <EmptyState icon={<MdiIcon path={mdiClock} size={24} />} title="No monitored hosts" description="Add hosts to monitor latency." />
        </Card>
      ) : (
        <div className={styles.grid}>
          {hosts.map((h, i) => (
            <LatencyCard key={h.id} host={h} color={COLORS[i % COLORS.length]} hours={hours} />
          ))}
        </div>
      )}
    </div>
  );
}

function LatencyCard({ host, color, hours }: { host: { id: string; label: string; host: string; latestLatencyMs: number | null }; color: string; hours: number }) {
  const { data } = useQuery({
    queryKey: ['latency-detail', host.id, hours],
    queryFn: () => api.getLatencyDetail(host.id, hours),
    refetchInterval: 5_000,
  });

  const chartData = data?.measurements.map((m) => ({
    time: new Date(m.timestamp).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }),
    ms: m.latencyMs,
  })) ?? [];

  return (
    <Card title={`${host.label} (${host.host})`}>
      <div className={styles.latencyValue}>{formatLatency(host.latestLatencyMs)}</div>
      {chartData.length > 0 && (
        <div className={styles.chart}>
          <ResponsiveContainer width="100%" height={120}>
            <LineChart data={chartData}>
              <XAxis dataKey="time" stroke="#6b7280" fontSize={10} tickCount={6} />
              <YAxis stroke="#6b7280" fontSize={10} unit=" ms" width={45} />
              <Tooltip
                contentStyle={{ background: '#1c1e21', border: '1px solid #2e3035', borderRadius: 6, fontSize: 12 }}
                formatter={(value) => [`${value} ms`, 'Latency']}
              />
              <Line type="monotone" dataKey="ms" stroke={color} strokeWidth={1.5} dot={false} />
            </LineChart>
          </ResponsiveContainer>
        </div>
      )}
    </Card>
  );
}
