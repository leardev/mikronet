import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api } from '../api';
import { Card, EmptyState } from '../components/ui';
import { Users, Search } from 'lucide-react';
import styles from './ClientsPage.module.css';

export function ClientsPage() {
  const [search, setSearch] = useState('');
  const { data: clients, isLoading } = useQuery({
    queryKey: ['clients', search],
    queryFn: () => api.getClients(undefined, search || undefined),
  });

  return (
    <div className={styles.page}>
      <div className={styles.header}>
        <h1 className={styles.title}>Clients</h1>
        <div className={styles.searchWrap}>
          <Search size={14} className={styles.searchIcon} />
          <input
            className={styles.searchInput}
            placeholder="Search by IP, MAC, or hostname..."
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
        </div>
      </div>

      <Card>
        {isLoading ? (
          <div className={styles.loading}>Loading...</div>
        ) : !clients || clients.length === 0 ? (
          <EmptyState icon={<Users size={24} />} title="No clients" description="ARP entries will appear once a router is connected." />
        ) : (
          <div className={styles.tableWrap}>
            <table className={styles.table}>
              <thead>
                <tr>
                  <th>IP Address</th>
                  <th>MAC Address</th>
                  <th>Hostname</th>
                  <th>Interface</th>
                  <th>Device</th>
                  <th>Last Seen</th>
                </tr>
              </thead>
              <tbody>
                {clients.map((c) => (
                  <tr key={c.id}>
                    <td className="mono">{c.ipAddress}</td>
                    <td className="mono">{c.macAddress}</td>
                    <td>{c.hostname ?? '—'}</td>
                    <td>{c.interface ?? '—'}</td>
                    <td>{c.deviceName}</td>
                    <td className={styles.caption}>{new Date(c.lastSeenAt).toLocaleString()}</td>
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
