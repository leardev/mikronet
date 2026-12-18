import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { mdiHistory } from '@mdi/js';
import { api, errorMessage, type DeviceDto } from '../../../api';
import { useToast } from '../../../hooks/useToast';
import { ConfigChangeList } from '../../ConfigChanges';
import { MdiIcon } from '../../MdiIcon';
import { Button, Card, EmptyState, Notice, SkeletonTable } from '../../ui';
import { formatDateTime } from '../deviceInsights';
import { useIsAdmin } from '../shared';
import styles from '../device.module.css';

/** What changed in the router's configuration, and when. */
export function ChangesTab({ device }: { device: DeviceDto }) {
  const isAdmin = useIsAdmin();
  const toast = useToast();
  const queryClient = useQueryClient();
  const { data, isLoading, error, refetch } = useQuery({
    queryKey: ['device-config', device.id],
    queryFn: () => api.getDeviceConfig(device.id),
    refetchInterval: 60_000,
  });
  const check = useMutation({
    mutationFn: () => api.checkDeviceConfig(device.id),
    onSuccess: ({ changes }) => {
      void queryClient.invalidateQueries({ queryKey: ['device-config', device.id] });
      void queryClient.invalidateQueries({ queryKey: ['config-changes'] });
      toast.success(changes === 0 ? 'No configuration changes' : `${changes} configuration change${changes === 1 ? '' : 's'} found`);
    },
    onError: (e) => toast.error(errorMessage(e)),
  });

  if (isLoading) return <div className={styles.stack}><Card title="Configuration changes"><SkeletonTable cols={3} rows={5} /></Card></div>;
  if (error || !data) {
    return (
      <EmptyState icon={<MdiIcon path={mdiHistory} size={24} />} title="Couldn't load the configuration history" description={error?.message}>
        <Button size="small" variant="secondary" onClick={() => refetch()}>Try again</Button>
      </EmptyState>
    );
  }
  return (
    <div className={styles.stack}>
      <div className={styles.toolbar}>
        <span className={styles.secondary}>
          {data.checkedAt
            ? `Last checked ${formatDateTime(data.checkedAt)} · every ${data.intervalSeconds / 60} min`
            : 'Waiting for the first reading'}
        </span>
        {isAdmin && (
          <span className={styles.toolbarEnd}>
            <Button size="small" variant="secondary" disabled={check.isPending || device.status !== 'Online'} onClick={() => check.mutate()}>
              {check.isPending ? 'Checking…' : 'Check now'}
            </Button>
          </span>
        )}
      </div>
      {data.unreadable.length > 0 && (
        <Notice tone="warning" title="Some settings can't be read">
          The API user has no permission for: {data.unreadable.join(', ')}. Changes there are not recorded.
        </Notice>
      )}
      <Card title="Configuration changes">
        {data.changeSets.length === 0 ? (
          <EmptyState
            icon={<MdiIcon path={mdiHistory} size={24} />}
            title="No changes recorded"
            description={data.firstReadAt ? `Nothing has changed since ${formatDateTime(data.firstReadAt)}.` : 'Changes are recorded after the first reading.'}
          />
        ) : <ConfigChangeList sets={data.changeSets} />}
      </Card>
      <p className={`${styles.muted} ${styles.small}`}>
        Passwords and keys are never read, so changes to them are not shown. Scripts are compared by fingerprint only.
      </p>
    </div>
  );
}
