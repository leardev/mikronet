import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { api, type AuditPageDto } from '../api';
import { Card, EmptyState, SkeletonTable } from './ui';
import { MdiIcon } from './MdiIcon';
import { mdiHistory, mdiChevronLeft, mdiChevronRight } from '@mdi/js';
import styles from './AuditLogTab.module.css';

const PAGE_SIZE = 25;

export function AuditLogTab() {
  const [page, setPage] = useState(1);

  const { data, isLoading } = useQuery<AuditPageDto>({
    queryKey: ['audit-log', page],
    queryFn: () => api.getAuditLog(page, PAGE_SIZE),
  });

  const totalPages = data ? Math.max(1, Math.ceil(data.total / data.pageSize)) : 1;

  return (
    <Card title="Audit Log">
      <div className={styles.container}>
        {isLoading ? <SkeletonTable cols={7} rows={8} /> : !data?.entries.length ? (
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
                {data.entries.map((entry) => (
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
          <div className={styles.pagination}>
            <button className={styles.pageBtn} disabled={page <= 1} onClick={() => setPage(p => p - 1)}>
              <MdiIcon path={mdiChevronLeft} size={14} /> Prev
            </button>
            <span className={styles.pageInfo}>Page {page} of {totalPages}</span>
            <button className={styles.pageBtn} disabled={page >= totalPages} onClick={() => setPage(p => p + 1)}>
              Next <MdiIcon path={mdiChevronRight} size={14} />
            </button>
          </div>
        )}
      </div>
    </Card>
  );
}
