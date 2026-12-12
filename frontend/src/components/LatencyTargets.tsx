import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { mdiDelete, mdiPlus, mdiPulse } from '@mdi/js';
import { api, ApiError, errorMessage, type MonitoredHostDto } from '../api';
import { Button, Card, EmptyState, IconButton, Input, Modal, Notice, SkeletonTable } from './ui';
import { MdiIcon } from './MdiIcon';
import { TargetIcon } from './TargetIcons';
import { useToast } from '../hooks/useToast';
import { useAuth } from '../hooks/useAuth';
import { formatLatency } from '../utils';
import styles from './AlertsTab.module.css';
import { DocsLink } from './DocsLink';

/** The hosts MikroNet pings for the dashboard's latency card and the internet-outage check. */
export function LatencyTargetsCard() {
  const queryClient = useQueryClient();
  const toast = useToast();
  const isAdmin = useAuth().role === 'admin';
  const { data: hosts, isLoading } = useQuery({ queryKey: ['latency-hosts'], queryFn: api.getLatencyHosts });
  const [label, setLabel] = useState('');
  const [host, setHost] = useState('');
  const [deleting, setDeleting] = useState<MonitoredHostDto | null>(null);

  const refresh = () => {
    queryClient.invalidateQueries({ queryKey: ['latency-hosts'] });
    queryClient.invalidateQueries({ queryKey: ['dashboard'] });
  };

  const addMut = useMutation({
    mutationFn: () => api.createLatencyHost({ label: label.trim(), host: host.trim() }),
    onSuccess: (h) => {
      refresh();
      setLabel('');
      setHost('');
      toast.success(`${h.label} added`);
    },
  });
  const deleteMut = useMutation({
    mutationFn: (id: string) => api.deleteLatencyHost(id),
    onSuccess: () => {
      refresh();
      toast.success(`${deleting?.label ?? 'Target'} deleted`);
      setDeleting(null);
    },
  });

  const err = addMut.error;
  const fieldError = (f: string) => (err instanceof ApiError && err.field === f ? err.message : undefined);
  const otherError = err && !(err instanceof ApiError && err.field) ? errorMessage(err) : null;

  function submit(e: React.FormEvent) {
    e.preventDefault();
    if (host.trim()) addMut.mutate();
  }

  return (
    <Card title="Latency Targets" actions={<DocsLink page="alerts.md#latency-targets-and-watchdog" topic="latency targets" />}>
      <p className={styles.hint}>
        MikroNet pings these hosts from the server. The dashboard shows their latency, and an internet outage is reported
        when at least two external targets stop answering at the same time.
      </p>
      {isLoading ? <SkeletonTable cols={4} rows={3} /> : !hosts?.length ? (
        <EmptyState icon={<MdiIcon path={mdiPulse} size={28} />} title="No latency targets" description={isAdmin ? 'Add a host to measure your internet connection.' : 'An admin can add hosts to measure the internet connection.'} compact />
      ) : (
        <div className={styles.tableWrap}>
          <table className={styles.table}>
            <thead>
              <tr>
                <th>Name</th>
                <th>Host</th>
                <th>Latest</th>
                {isAdmin && <th style={{ width: 48 }}><span className="sr-only">Actions</span></th>}
              </tr>
            </thead>
            <tbody>
              {hosts.map(h => (
                <tr key={h.id}>
                  <td><span className={styles.targetName}><TargetIcon target={h} />{h.label}</span></td>
                  <td className={styles.hostCell} title={h.host}>{h.host}</td>
                  <td className={styles.num}>{formatLatency(h.latestLatencyMs)}</td>
                  {isAdmin && <td>
                    <div className={styles.rowActions}>
                      <IconButton icon={mdiDelete} label={`Delete ${h.label}`} danger onClick={() => setDeleting(h)} />
                    </div>
                  </td>}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {isAdmin && <form className={styles.addTarget} onSubmit={submit} noValidate>
        <Input label="Name (optional)" placeholder="Quad9" value={label} maxLength={200} error={fieldError('label')}
          onChange={e => { setLabel(e.target.value); addMut.reset(); }} />
        <Input label="Host or IP address" placeholder="9.9.9.9 or dns.quad9.net" value={host} error={fieldError('host')}
          onChange={e => { setHost(e.target.value); addMut.reset(); }} />
        <div className={styles.formActions}>
          <Button type="submit" disabled={!host.trim() || addMut.isPending}>
            <MdiIcon path={mdiPlus} size={14} /> {addMut.isPending ? 'Adding…' : 'Add target'}
          </Button>
        </div>
      </form>}
      {otherError && <Notice tone="error" title="Couldn't add the target">{otherError}</Notice>}

      <Modal
        open={deleting !== null}
        onClose={() => setDeleting(null)}
        title={`Delete ${deleting?.label ?? 'target'}?`}
        footer={<>
          <Button variant="secondary" onClick={() => setDeleting(null)}>Cancel</Button>
          <Button variant="danger" disabled={deleteMut.isPending} onClick={() => deleting && deleteMut.mutate(deleting.id)}>
            {deleteMut.isPending ? 'Deleting…' : 'Delete target'}
          </Button>
        </>}
      >
        <p>MikroNet stops pinging {deleting?.host} and deletes its latency history.</p>
        {deleteMut.isError && <Notice tone="error">Couldn't delete the target: {errorMessage(deleteMut.error)}</Notice>}
      </Modal>
    </Card>
  );
}
