import { useQuery } from '@tanstack/react-query';
import { api, type ModuleId } from '../api';
import { useAuth } from './useAuth';

export interface ModuleDefinition {
  id: ModuleId;
  label: string;
  /** What stops being collected when the module is off. */
  saves: string;
}

export const MODULES: ModuleDefinition[] = [
  { id: 'clients', label: 'Clients', saves: 'Client session history and ARP-ping liveness checks on the router.' },
  { id: 'traffic', label: 'Traffic', saves: 'Per-application traffic history (largest table), unless Map or Reports still need it.' },
  { id: 'connections', label: 'Connections', saves: 'The live connection snapshot held in memory.' },
  { id: 'security', label: 'Security', saves: 'Intrusion detection: connection/DNS/log/ARP analysis, address-list polling and threat-intel feed downloads.' },
  { id: 'map', label: 'Map', saves: 'Hourly per-country traffic summaries and the live geo view.' },
  { id: 'topology', label: 'Topology', saves: 'Neighbor, bridge-host and VLAN queries on every device poll.' },
  { id: 'dns', label: 'DNS', saves: 'Storing DNS queries received via syslog.' },
  { id: 'watchdog', label: 'Watchdog', saves: 'Scheduled DNS/ping checks of watchdog targets.' },
  { id: 'logs', label: 'Logs', saves: 'Router log buffering and live push; the stream stays open only if Security is on.' },
  { id: 'reports', label: 'Reports', saves: 'Scheduled weekly report generation.' },
];

/**
 * Enabled modules. Unknown while loading (nothing module-specific is shown yet, so pages and nav
 * entries don't flash in and out); if the request fails, everything counts as enabled.
 */
export function useModules() {
  const { loading: authLoading, authenticated } = useAuth();
  const { data, isPending, isError } = useQuery({
    queryKey: ['modules'],
    queryFn: api.getModules,
    staleTime: 60_000,
    enabled: !authLoading && authenticated,
  });

  const isEnabled = (id: ModuleId): boolean | undefined => {
    if (isPending) return undefined;
    if (isError || !data) return true;
    return data.find((m) => m.id === id)?.enabled ?? true;
  };

  return { modules: data, isLoading: isPending, isEnabled };
}
