import { useMutation, useQueryClient } from '@tanstack/react-query';
import { mdiAlertOctagon, mdiAlert, mdiInformationOutline } from '@mdi/js';
import { api, errorMessage, type IdsIncidentDto, type IdsSeverity, type PublicServiceSaveDto } from '../../api';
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

/** "NAS (192.168.1.10)": which of a client's addresses is meant. */
export function clientLabel(i: Pick<IdsIncidentDto, 'clientName' | 'clientIp'>): string | null {
  return i.clientName && i.clientIp ? `${i.clientName} (${i.clientIp})` : i.clientName ?? i.clientIp;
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

/** What marking a service as public does, shown wherever it can be marked. */
export const PUBLIC_MARK_HINT = "A public service no longer raises incidents for being reachable, for large transfers to visitors, or for blocklisted hosts and Tor exits that connect to it, and what its visitors download doesn't count as unusual upload. On the standard ports of remote desktop, databases and file sharing, blocklisted hosts are still reported.";

/** Marks a service as public on purpose, or takes the mark back. `host` names the client in the messages. */
export function usePublicService() {
  const queryClient = useQueryClient();
  const toast = useToast();
  const undo = useUndo();
  return useMutation({
    mutationFn: ({ client, protocol, port, public: isPublic }: PublicServiceSaveDto & { host: string }) =>
      api.setPublicService({ client, protocol, port, public: isPublic }),
    onSuccess: ({ changed }, { host, ...dto }) => {
      const { client, protocol, port } = dto;
      toast.success(`${protocol} ${port} on ${host} ${dto.public ? 'marked as public' : 'no longer marked as public'}`,
        changed ? { label: 'Undo', onClick: () => undo(() => api.setPublicService({ client, protocol, port, public: !dto.public })) } : undefined);
      void queryClient.invalidateQueries({ queryKey: ['ids-live'] });
      // Pending until the new state is on screen
      return queryClient.invalidateQueries({ queryKey: ['ids'] });
    },
    onError: (e) => toast.error(errorMessage(e)),
  });
}
