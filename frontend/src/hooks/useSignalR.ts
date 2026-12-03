import { useEffect, useRef, useCallback } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { useToast, type ToastType } from './useToast';
import { isLivePaused } from './useLivePause';
import { accessToken } from '../api';

const ALERT_TOASTS: Record<string, ToastType> = { success: 'success', info: 'info', warning: 'warning', critical: 'error' };

/**
 * Connects to the SignalR hub and invalidates React Query caches on events.
 * Falls back gracefully if the hub is unavailable. The hub needs a signed-in user, so nothing is
 * connected until `enabled`.
 */
export function useSignalR(enabled: boolean) {
  const queryClient = useQueryClient();
  const { toast, info, error } = useToast();
  const connectionRef = useRef<{ stop: () => Promise<void> } | null>(null);
  const mountedRef = useRef(true);

  const connect = useCallback(async () => {
    try {
      // Dynamic import to avoid bundling @microsoft/signalr if not used
      const signalR = await import('@microsoft/signalr');
      const connection = new signalR.HubConnectionBuilder()
        .withUrl('/hubs/network', { accessTokenFactory: accessToken })
        .withAutomaticReconnect([0, 2000, 5000, 10000, 30000])
        .build();

      connection.on('DeviceStatusChanged', (data: { name: string; status: string }) => {
        queryClient.invalidateQueries({ queryKey: ['dashboard'] });
        queryClient.invalidateQueries({ queryKey: ['devices'] });
        if (data.status === 'Offline' || data.status === 'Error') {
          error(`Device ${data.name} is ${data.status.toLowerCase()}`);
        }
      });

      connection.on('ClientConnected', () => {
        if (!isLivePaused()) queryClient.invalidateQueries({ queryKey: ['clients'] });
      });

      connection.on('ClientDisconnected', () => {
        if (!isLivePaused()) queryClient.invalidateQueries({ queryKey: ['clients'] });
      });

      connection.on('MetricsUpdated', () => {
        queryClient.invalidateQueries({ queryKey: ['dashboard'] });
      });

      connection.on('AlertTriggered', (data: { eventType: string; severity: string; message: string }) => {
        toast(ALERT_TOASTS[data.severity] ?? 'info', data.message);
        queryClient.invalidateQueries({ queryKey: ['alert-notifications'] });
      });

      connection.on('FirmwareAvailable', (data: { version: string; channel: string }) => {
        info(`RouterOS ${data.version} (${data.channel}) is available`);
        queryClient.invalidateQueries({ queryKey: ['firmware'] });
      });

      connection.on('AuditEvent', () => {
        queryClient.invalidateQueries({ queryKey: ['audit'] });
      });

      connection.on('IncidentsChanged', () => {
        queryClient.invalidateQueries({ queryKey: ['incidents'] });
      });

      connection.on('ConfigChanged', () => {
        queryClient.invalidateQueries({ queryKey: ['config-changes'] });
        queryClient.invalidateQueries({ queryKey: ['device-config'] });
      });

      // Only mounted queries refetch, so this costs nothing when the Security page is closed
      connection.on('IdsIncident', () => {
        queryClient.invalidateQueries({ queryKey: ['ids'] });
        queryClient.invalidateQueries({ queryKey: ['incidents'] });
      });

      await connection.start();
      connectionRef.current = connection;
    } catch {
      // SignalR not available — fall back to polling (already configured)
    }
  }, [queryClient, toast, info, error]);

  useEffect(() => {
    if (!enabled) return;
    mountedRef.current = true;
    connect();

    return () => {
      mountedRef.current = false;
      connectionRef.current?.stop().catch(() => {});
    };
  }, [connect, enabled]);
}
