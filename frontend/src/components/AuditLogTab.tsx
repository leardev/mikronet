import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api, type AuditEntryDto, type Page } from '../api';
import { Card, EmptyState, SkeletonTable, Pagination } from './ui';
import { MdiIcon } from './MdiIcon';
import { mdiHistory } from '@mdi/js';
import styles from './AuditLogTab.module.css';

const PAGE_SIZE = 25;

export function AuditLogTab() {
  const [page, setPage] = useState(1);

  const { data, isLoading } = useQuery<Page<AuditEntryDto>>({
    queryKey: ['audit-log', page],
    queryFn: () => api.getAuditLog(page, PAGE_SIZE),
  });

  const totalPages = data ? Math.max(1, Math.ceil(data.total / data.pageSize)) : 1;

  return (
    <Card title="Audit Log">
      <div className={styles.container}>
        {isLoading ? <SkeletonTable cols={7} rows={8} /> : !data?.items.length ? (
          <EmptyState icon={<MdiIcon path={mdiHistory} size={32} />} title="No audit entries" description="Actions performed in the application will be logged here." />
        ) : (
          <div className={styles.tableWrap}>
            <table className={styles.table}>
              <thead>
                <tr>
                  <th>Timestamp</th>
                  <th>User</th>
                  <th>Action</th>
                  <th>Entity Type</th>
                  <th>Entity ID</th>
                  <th>Details</th>
                  <th>IP Address</th>
                </tr>
              </thead>
              <tbody>
                {data.items.map((entry) => (
                  <tr key={entry.id}>
                    <td>{new Date(entry.timestamp).toLocaleString()}</td>
                    <td>{entry.username ?? '—'}</td>
                    <td>{entry.action}</td>
                    <td>{entry.entityType}</td>
                    <td className={styles.mono}>{entry.entityId ?? '—'}</td>
                    <td><span className={styles.truncated} title={entry.details ?? ''}>{entry.details ?? '—'}</span></td>
                    <td className={styles.mono}>{entry.ipAddress ?? '—'}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}

        {data && data.total > PAGE_SIZE && (
          <Pagination page={page} totalPages={totalPages} onChange={setPage} />
        )}
      </div>
    </Card>
  );
}
