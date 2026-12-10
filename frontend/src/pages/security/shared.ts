import { useQueryClient } from '@tanstack/react-query';
import { mdiAlertOctagon, mdiAlert, mdiInformationOutline } from '@mdi/js';
import { errorMessage, type IdsIncidentDto, type IdsSeverity } from '../../api';
import { useToast } from '../../hooks/useToast';
import styles from '../SecurityPage.module.css';

export const SEVERITY_META: Record<IdsSeverity, { icon: string; label: string; className: string }> = {
  critical: { icon: mdiAlertOctagon, label: 'Critical', className: styles.sevCritical },
  warning: { icon: mdiAlert, label: 'Warning', className: styles.sevWarning },
  info: { icon: mdiInformationOutline, label: 'Info', className: styles.sevInfo },
};

export const MUTE_DURATIONS: { label: string; hours: number | null }[] = [
  { label: '24 hours', hours: 24 },
  { label: '7 days', hours: 24 * 7 },
  { label: '30 days', hours: 24 * 30 },
  { label: 'Until removed', hours: null },
];

export function formatDateTime(ts: string): string {
  return new Date(ts).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', second: '2-digit' });
}

export function clientText(i: Pick<IdsIncidentDto, 'clientName' | 'clientIp' | 'clientKey'>): string | null {
  return i.clientName ?? i.clientIp ?? i.clientKey;
}

export function peerText(i: Pick<IdsIncidentDto, 'peerDomain' | 'peerIp' | 'port'>): string | null {
  const host = i.peerDomain ?? i.peerIp;
  if (!host) return i.port !== null ? `port ${i.port}` : null;
  return i.port !== null ? `${host}:${i.port}` : host;
}

/** Runs the reverse of an action from its "Undo" toast, then refreshes what it changed. */
export function useUndo(): (reverse: () => Promise<unknown>) => void {
  const queryClient = useQueryClient();
  const toast = useToast();
  return (reverse) => {
    reverse()
      .then(() => {
        void queryClient.invalidateQueries({ queryKey: ['ids'] });
        void queryClient.invalidateQueries({ queryKey: ['ids-live'] });
      })
      .catch((e) => toast.error(`Undo failed: ${errorMessage(e)}`));
  };
}
