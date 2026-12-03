import { useEffect, useRef, useCallback } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { useToast } from './useToast';
import { isLivePaused } from './useLivePause';

/**
 * Connects to the SignalR hub and invalidates React Query caches on events.
 * Falls back gracefully if the hub is unavailable.
 */
export function useSignalR() {
  const queryClient = useQueryClient();
  const { info, warning } = useToast();
  const connectionRef = useRef<{ stop: () => Promise<void> } | null>(null);
  const mountedRef = useRef(true);

  const connect = useCallback(async () => {
    try {
      // Dynamic import to avoid bundling @microsoft/signalr if not used
      const signalR = await import('@microsoft/signalr');
      const connection = new signalR.HubConnectionBuilder()
        .withUrl('/hubs/network')
        .withAutomaticReconnect([0, 2000, 5000, 10000, 30000])
        .build();

      connection.on('DeviceStatusChanged', (data: { name: string; status: string }) => {
        queryClient.invalidateQueries({ queryKey: ['dashboard'] });
        queryClient.invalidateQueries({ queryKey: ['devices'] });
        if (data.status === 'Offline' || data.status === 'Error') {
          warning(`Device ${data.name} is ${data.status.toLowerCase()}`);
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

      connection.on('AlertTriggered', (data: { eventType: string; message: string }) => {
        info(data.message);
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
  }, [queryClient, info, warning]);

  useEffect(() => {
    mountedRef.current = true;
    connect();

    return () => {
      mountedRef.current = false;
      connectionRef.current?.stop().catch(() => {});
    };
  }, [connect]);
}
