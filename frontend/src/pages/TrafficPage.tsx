import { useQuery } from '@tanstack/react-query';
import { api } from '../api';
import { Card, EmptyState } from '../components/ui';
import { formatBytes } from '../utils';
import { Activity } from 'lucide-react';
import { BarChart, Bar, XAxis, YAxis, Tooltip, ResponsiveContainer, Cell } from 'recharts';
import styles from './TrafficPage.module.css';

const COLORS = ['#006fff', '#00b373', '#f5a623', '#f03d3d', '#00b4d8', '#4da6ff', '#9ea3ad', '#6b7280'];

export function TrafficPage() {
  const { data, isLoading } = useQuery({
    queryKey: ['traffic'],
    queryFn: () => api.getTrafficApplications(24),
  });

  const chartData = data?.applications.slice(0, 10).map((a) => ({
    name: a.application,
    total: a.totalBytes,
    tx: a.txBytes,
    rx: a.rxBytes,
  })) ?? [];

  return (
    <div className={styles.page}>
      <h1 className={styles.title}>Traffic by Application</h1>

      {isLoading ? (
        <div className={styles.loading}>Loading...</div>
      ) : !data || data.applications.length === 0 ? (
        <Card>
          <EmptyState icon={<Activity size={24} />} title="No traffic data" description="Traffic analysis will appear once devices are reporting." />
        </Card>
      ) : (
        <>
          <div className={styles.statsRow}>
            <Card title="Upload">
              <div className={styles.bigStat}>{formatBytes(data.totalTxBytes)}</div>
            </Card>
            <Card title="Download">
              <div className={styles.bigStat}>{formatBytes(data.totalRxBytes)}</div>
            </Card>
          </div>

          <Card title="Top Applications (24h)">
            <div className={styles.chart}>
              <ResponsiveContainer width="100%" height={300}>
                <BarChart data={chartData} layout="vertical" margin={{ left: 80 }}>
                  <XAxis type="number" tickFormatter={(v: number) => formatBytes(v)} stroke="#6b7280" fontSize={11} />
                  <YAxis type="category" dataKey="name" stroke="#6b7280" fontSize={12} width={80} />
                  <Tooltip
                    contentStyle={{ background: '#1c1e21', border: '1px solid #2e3035', borderRadius: 6, fontSize: 12 }}
                    formatter={(value: number) => formatBytes(value)}
                  />
                  <Bar dataKey="total" radius={[0, 4, 4, 0]}>
                    {chartData.map((_, i) => (
                      <Cell key={i} fill={COLORS[i % COLORS.length]} />
                    ))}
                  </Bar>
                </BarChart>
              </ResponsiveContainer>
            </div>
          </Card>

          <Card title="Application Breakdown">
            <div className={styles.tableWrap}>
              <table className={styles.table}>
                <thead>
                  <tr>
                    <th>Application</th>
                    <th>Upload</th>
                    <th>Download</th>
                    <th>Total</th>
                    <th>%</th>
                  </tr>
                </thead>
                <tbody>
                  {data.applications.map((a) => (
                    <tr key={a.application}>
                      <td className={styles.appName}>{a.application}</td>
                      <td>{formatBytes(a.txBytes)}</td>
                      <td>{formatBytes(a.rxBytes)}</td>
                      <td>{formatBytes(a.totalBytes)}</td>
                      <td>{a.percentage}%</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </Card>
        </>
      )}
    </div>
  );
}
