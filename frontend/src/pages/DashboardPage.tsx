import { useQuery } from '@tanstack/react-query';
import { api } from '../api';
import { StatCard, Card, StatusBadge, EmptyState } from '../components/ui';
import { formatBitsPerSec, formatUptime } from '../utils';
import { Server } from 'lucide-react';
import styles from './DashboardPage.module.css';

export function DashboardPage() {
  const { data, isLoading } = useQuery({ queryKey: ['dashboard'], queryFn: api.getDashboard });

  if (isLoading) return <div className={styles.loading}>Loading...</div>;
  if (!data) return <EmptyState icon={<Server size={24} />} title="No data" description="Connect a device to get started." />;

  return (
    <div className={styles.page}>
      <div className={styles.stats}>
        <StatCard label="Devices" value={data.totalDevices} />
        <StatCard label="Online" value={data.onlineDevices} />
        <StatCard label="Clients" value={data.totalClients} />
        <StatCard label="Throughput ↑" value={formatBitsPerSec(data.totalThroughputTx)} />
        <StatCard label="Throughput ↓" value={formatBitsPerSec(data.totalThroughputRx)} />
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
              <span className={styles.wanLabel}>WAN IP</span>
              <span className="mono">{data.wanInfo.ipAddress ?? '—'}</span>
            </div>
            <div className={styles.wanItem}>
              <span className={styles.wanLabel}>Gateway</span>
              <span className="mono">{data.wanInfo.gateway ?? '—'}</span>
            </div>
            <div className={styles.wanItem}>
              <span className={styles.wanLabel}>DNS</span>
              <span className="mono">{data.wanInfo.dns1 ?? '—'}{data.wanInfo.dns2 ? `, ${data.wanInfo.dns2}` : ''}</span>
            </div>
            <div className={styles.wanItem}>
              <span className={styles.wanLabel}>Uptime</span>
              <span>{formatUptime(data.wanInfo.uptimeSeconds)}</span>
            </div>
          </div>
        </Card>
      )}

      <Card title="Devices">
        {data.devices.length === 0 ? (
          <EmptyState icon={<Server size={24} />} title="No devices" description="Add a Mikrotik device to get started." />
        ) : (
          <div className={styles.tableWrap}>
            <table className={styles.table}>
              <thead>
                <tr>
                  <th>Status</th>
                  <th>Name</th>
                  <th>Type</th>
                  <th>IP Address</th>
                  <th>Model</th>
                  <th>Uptime</th>
                </tr>
              </thead>
              <tbody>
                {data.devices.map((d) => (
                  <tr key={d.id}>
                    <td><StatusBadge status={d.status} /></td>
                    <td className={styles.deviceName}>{d.name}</td>
                    <td>{d.deviceType}</td>
                    <td className="mono">{d.host}</td>
                    <td>{d.model ?? '—'}</td>
                    <td>{formatUptime(d.uptimeSeconds)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>
    </div>
  );
}
