import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { mdiDelete, mdiPencil, mdiPlus, mdiStopCircleOutline, mdiWrenchClock } from '@mdi/js';
import { api, errorMessage, type MaintenanceSave, type MaintenanceWindow } from '../api';
import { useToast } from '../hooks/useToast';
import { useUrlState } from '../hooks/useUrlState';
import { MdiIcon } from './MdiIcon';
import { Button, Card, ConfirmModal, EmptyState, IconButton, Input, LoadError, Modal, SegmentedControl, SkeletonTable, StatusBadge } from './ui';
import { formatDateTime } from './device/deviceInsights';
import { useTick } from './device/shared';
import styles from './Maintenance.module.css';
import { DocsLink } from './DocsLink';

type Phase = 'active' | 'planned' | 'over';

function phaseOf(w: MaintenanceWindow, now: number): Phase {
  if (Date.parse(w.endsAt) <= now) return 'over';
  return Date.parse(w.startsAt) <= now ? 'active' : 'planned';
}

const PHASE = {
  active: { label: 'Active', variant: 'warning' },
  planned: { label: 'Planned', variant: 'info' },
  over: { label: 'Over', variant: 'muted' },
} as const;

function useMaintenance() {
  const tick = useTick(30_000);
  const { data, isLoading, dataUpdatedAt, error, refetch } = useQuery({ queryKey: ['maintenance'], queryFn: api.getMaintenance, refetchInterval: 60_000 });
  // A window just saved or ended starts or ends after the last tick, but before it was fetched
  return { data, isLoading, error, refetch, now: Math.max(tick, dataUpdatedAt) };
}

/** Runs a change and refreshes everything that depends on maintenance windows. */
function useMaintenanceMutation<T>(fn: (arg: T) => Promise<unknown>, done: string, after?: () => void) {
  const queryClient = useQueryClient();
  const toast = useToast();
  return useMutation({
    mutationFn: fn,
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['maintenance'] });
      void queryClient.invalidateQueries({ queryKey: ['problems'] });
      toast.success(done);
      after?.();
    },
    onError: (e) => toast.error(errorMessage(e)),
  });
}

/** Settings → Alerts: every window with its state. */
export function MaintenanceCard() {
  const { data: windows, isLoading, error, refetch, now } = useMaintenance();
  const { data: devices } = useQuery({ queryKey: ['devices'], queryFn: api.getDevices });
  const [editing, setEditing] = useState<MaintenanceWindow | null>(null);
  const [deleting, setDeleting] = useState<MaintenanceWindow | null>(null);
  // In the URL, so the command palette can open the form
  const [planning, setPlanning] = useUrlState('maintenance');
  const end = useMaintenanceMutation((id: string) => api.endMaintenance(id), 'Maintenance ended');
  const remove = useMaintenanceMutation((id: string) => api.deleteMaintenance(id), 'Maintenance window deleted', () => setDeleting(null));
  const deviceNames = (w: MaintenanceWindow) => w.allDevices
    ? 'Whole network'
    : w.deviceIds.map(id => devices?.find(d => d.id === id)?.name ?? 'Deleted device').join(', ');

  return (
    <Card title="Maintenance Windows" actions={<><DocsLink page="alerts.md#maintenance-windows" topic="maintenance windows" /><Button size="small" onClick={() => setPlanning('new')}><MdiIcon path={mdiPlus} size={14} /> Plan maintenance</Button></>}>
      <p className={styles.hint}>
        Device alerts stay quiet during planned work. A problem that is still there when the window ends alerts then. Security and certificate alerts are never silenced.
      </p>
      {isLoading ? <SkeletonTable cols={4} rows={2} /> : error && !windows ? (
        <LoadError what="maintenance windows" error={error} onRetry={() => void refetch()} />
      ) : !windows?.length ? (
        <EmptyState icon={<MdiIcon path={mdiWrenchClock} size={32} />} title="No maintenance planned" description="Plan a window before you update or move devices." />
      ) : (
        <ul className={styles.list} aria-label="Maintenance windows">
          {windows.map(w => {
            const phase = phaseOf(w, now);
            return (
              <li key={w.id} className={styles.row}>
                <StatusBadge status={PHASE[phase].label} variant={PHASE[phase].variant} />
                <div className={styles.main}>
                  <span className={styles.name}>{w.name}</span>
                  <span className={styles.meta}>{formatDateTime(w.startsAt)} – {formatDateTime(w.endsAt)} · {deviceNames(w)}</span>
                </div>
                <div className={styles.actions}>
                  {phase === 'active' && <IconButton icon={mdiStopCircleOutline} label="End now" disabled={end.isPending} onClick={() => end.mutate(w.id)} />}
                  {phase !== 'over' && <IconButton icon={mdiPencil} label="Edit" onClick={() => setEditing(w)} />}
                  <IconButton icon={mdiDelete} label={`Delete ${w.name}`} danger onClick={() => setDeleting(w)} />
                </div>
              </li>
            );
          })}
        </ul>
      )}
      {editing && <MaintenanceModal window={editing} onClose={() => setEditing(null)} />}
      <ConfirmModal
        open={deleting !== null}
        title={`Delete ${deleting?.name ?? 'maintenance window'}?`}
        confirmLabel="Delete window"
        pending={remove.isPending}
        onConfirm={() => deleting && remove.mutate(deleting.id)}
        onClose={() => setDeleting(null)}
      >
        {deleting && phaseOf(deleting, now) === 'over'
          ? 'The window is over; only its entry in this list is removed.'
          : 'Device alerts are no longer silenced for this window.'}
      </ConfirmModal>
      {planning === 'new' && <MaintenanceModal onClose={() => setPlanning(null)} />}
    </Card>
  );
}

/** Device page: shows that the device's alerts are quiet right now. */
export function MaintenanceBadge({ deviceId }: { deviceId: string }) {
  const { data, now } = useMaintenance();
  const active = data?.find(w => phaseOf(w, now) === 'active' && (w.allDevices || w.deviceIds.includes(deviceId)));
  if (!active) return null;
  return <StatusBadge status="Maintenance" variant="warning" icon={mdiWrenchClock} title={`${active.name}, until ${formatDateTime(active.endsAt)}`} />;
}

export function MaintenanceButton({ deviceId }: { deviceId: string }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button variant="secondary" size="small" onClick={() => setOpen(true)}>Maintenance</Button>
      {open && <MaintenanceModal deviceId={deviceId} onClose={() => setOpen(false)} />}
    </>
  );
}

/** ISO time → value of a datetime-local input, in the browser's time zone. */
function toLocalInput(ms: number): string {
  const d = new Date(ms);
  return new Date(ms - d.getTimezoneOffset() * 60_000).toISOString().slice(0, 16);
}

const DURATIONS = [{ value: 30, label: '30 min' }, { value: 60, label: '1 h' }, { value: 120, label: '2 h' }, { value: 480, label: '8 h' }];

function MaintenanceModal({ window: w, deviceId, onClose }: { window?: MaintenanceWindow; deviceId?: string; onClose: () => void }) {
  const { data: devices } = useQuery({ queryKey: ['devices'], queryFn: api.getDevices });
  const [initial] = useState(() => {
    const now = Date.now();
    return {
      name: w?.name ?? 'Planned maintenance',
      start: toLocalInput(w ? Date.parse(w.startsAt) : now),
      end: toLocalInput(w ? Date.parse(w.endsAt) : now + 3_600_000),
    };
  });
  const [name, setName] = useState(initial.name);
  const [start, setStart] = useState(initial.start);
  const [end, setEnd] = useState(initial.end);
  const [all, setAll] = useState(w?.allDevices ?? false);
  const [selected, setSelected] = useState(() => new Set(w?.deviceIds ?? (deviceId ? [deviceId] : [])));
  const save = useMaintenanceMutation(
    (dto: MaintenanceSave) => w ? api.updateMaintenance(w.id, dto) : api.createMaintenance(dto),
    w ? 'Maintenance window saved' : 'Maintenance planned',
    onClose,
  );

  const minutes = (Date.parse(end) - Date.parse(start)) / 60_000;
  const problem = !name.trim() ? 'Enter a name.'
    : !(minutes > 0) ? 'The end must be after the start.'
    : !all && selected.size === 0 ? 'Choose at least one device.'
    : null;

  function toggle(id: string) {
    const next = new Set(selected);
    if (!next.delete(id)) next.add(id);
    setSelected(next);
  }

  return (
    <Modal open onClose={onClose} title={w ? 'Edit maintenance' : 'Plan maintenance'} footer={
      <div className={styles.footer}>
        <Button variant="secondary" onClick={onClose}>Cancel</Button>
        <Button
          disabled={!!problem || save.isPending}
          onClick={() => save.mutate({
            name: name.trim(), startsAt: new Date(start).toISOString(), endsAt: new Date(end).toISOString(), allDevices: all, deviceIds: all ? [] : [...selected],
          })}
        >
          Save
        </Button>
      </div>
    }>
      <div className={styles.form}>
        <Input label="Name" value={name} maxLength={200} onChange={e => setName(e.target.value)} />
        <div className={styles.times}>
          <Input label="Start" type="datetime-local" value={start} onChange={e => setStart(e.target.value)} />
          <Input label="End" type="datetime-local" value={end} onChange={e => setEnd(e.target.value)} />
        </div>
        <SegmentedControl
          aria-label="Duration"
          options={DURATIONS}
          value={minutes}
          onChange={m => { if (!Number.isNaN(Date.parse(start))) setEnd(toLocalInput(Date.parse(start) + m * 60_000)); }}
        />
        <SegmentedControl
          aria-label="Affects"
          options={[{ value: 'devices', label: 'Selected devices' }, { value: 'all', label: 'Whole network' }]}
          value={all ? 'all' : 'devices'}
          onChange={v => setAll(v === 'all')}
        />
        {!all && (
          <div className={styles.devices} role="group" aria-label="Devices">
            {(devices ?? []).filter(d => d.source !== 'UniFi').map(d => (
              <label key={d.id} className={styles.device}>
                <input type="checkbox" checked={selected.has(d.id)} onChange={() => toggle(d.id)} />
                {d.name}
              </label>
            ))}
          </div>
        )}
        {problem && <span className={styles.problem} role="alert">{problem}</span>}
      </div>
    </Modal>
  );
}
