import { useEffect } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { useToast, type ToastType } from './useToast';
import { isLivePaused, onLivePauseChange } from './useLivePause';
import { connectLiveEvents, onLiveEvent } from '../liveEvents';

const ALERT_TOASTS: Record<string, ToastType> = { success: 'success', info: 'info', warning: 'warning', critical: 'error' };

/** Events for the same data within this window cause one refetch (every device poll sends MetricsUpdated). */
const COALESCE_MS = 1000;

/**
 * Keeps the live-updates stream open and refreshes React Query caches on its events. The stream
 * needs a signed-in user, so nothing is connected until `enabled`.
 */
export function useLiveEvents(enabled: boolean) {
  const queryClient = useQueryClient();
  const { toast, info, error } = useToast();

  useEffect(() => {
    if (!enabled) return;
    let missed = false;
    const pending = new Map<string, ReturnType<typeof setTimeout>>();
    const invalidateKey = (queryKey: readonly string[]) => {
      const id = JSON.stringify(queryKey);
      if (pending.has(id)) return;
      pending.set(id, setTimeout(() => {
        pending.delete(id);
        void queryClient.invalidateQueries({ queryKey });
      }, COALESCE_MS));
    };
    // Everything on screen; a request already running is not started over
    const invalidateAll = () => void queryClient.invalidateQueries(undefined, { cancelRefetch: false });
    const invalidate = (...keys: string[]) => keys.forEach(k => invalidateKey([k]));
    const unsubscribe = [
      onLiveEvent<{ name: string; status: string }>('DeviceStatusChanged', data => {
        invalidate('dashboard', 'devices');
        if (data.status === 'Offline' || data.status === 'Error') error(`Device ${data.name} is ${data.status.toLowerCase()}`);
      }),
      onLiveEvent('ClientConnected', () => { if (isLivePaused()) missed = true; else invalidate('clients'); }),
      onLiveEvent('ClientDisconnected', () => { if (isLivePaused()) missed = true; else invalidate('clients'); }),
      // The dashboard and the page of the polled device refresh with every poll; they only poll as a fallback
      onLiveEvent<{ deviceId: string }>('MetricsUpdated', data => {
        invalidate('dashboard');
        invalidateKey(['device', data.deviceId]);
      }),
      onLiveEvent<{ severity: string; message: string }>('AlertTriggered', data => {
        toast(ALERT_TOASTS[data.severity] ?? 'info', data.message);
        invalidate('alert-notifications');
      }),
      onLiveEvent<{ version: string; channel: string }>('FirmwareAvailable', data => {
        info(`RouterOS ${data.version} (${data.channel}) is available`);
        invalidate('firmware-status');
      }),
      onLiveEvent('AuditEvent', () => invalidate('audit-log')),
      onLiveEvent('ProblemsChanged', () => invalidate('problems')),
      onLiveEvent('ConfigChanged', () => invalidate('config-changes', 'device-config')),
      // Only mounted queries refetch, so this costs nothing when the Security page is closed
      onLiveEvent('IdsIncident', () => invalidate('ids', 'problems')),
      // Events were dropped on the way (or the stream reconnected): everything on screen may be stale
      onLiveEvent('Resync', () => { if (isLivePaused()) missed = true; else invalidateAll(); }),
    ];
    // What was held back while paused is fetched on resume
    const stopWatchingPause = onLivePauseChange(() => {
      if (isLivePaused() || !missed) return;
      missed = false;
      invalidateAll();
    });
    const disconnect = connectLiveEvents();
    return () => {
      disconnect();
      unsubscribe.forEach(u => u());
      stopWatchingPause();
      pending.forEach(clearTimeout);
    };
  }, [enabled, queryClient, toast, info, error]);
}
