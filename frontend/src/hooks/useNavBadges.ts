import { useQuery } from '@tanstack/react-query';
import { api, type DeviceDto } from '../api';
import { LIVE_FALLBACK_MS } from '../liveEvents';

export interface NavBadge {
  count: number;
  tone: 'error' | 'warning';
  /** Spelled out for the tooltip and screen readers */
  title: string;
}

/** Devices that need a look: down, or with open issues. */
function devicesNeedingAttention(devices: DeviceDto[]): { count: number; critical: boolean } {
  const flagged = devices.filter(d => d.status !== 'Online' || (d.insightsState === 'ok' && d.issues.worst !== null));
  const critical = flagged.some(d => d.status !== 'Online' || d.issues.worst === 'critical');
  return { count: flagged.length, critical };
}

/**
 * Counts for the sidebar: devices needing attention, open problems, and open, unacknowledged security incidents. They share the
 * Devices and Security pages' queries, so visiting those pages refreshes them too.
 */
export function useNavBadges(enabled: boolean, securityEnabled: boolean): Record<string, NavBadge | undefined> {
  const { data: devices } = useQuery({
    queryKey: ['devices'],
    queryFn: api.getDevices,
    enabled,
    refetchInterval: 30_000,
  });
  const { data: ids } = useQuery({
    queryKey: ['ids', 'summary', 24],
    queryFn: () => api.getIdsSummary(24),
    enabled: enabled && securityEnabled,
    refetchInterval: 60_000,
  });

  const { data: problems } = useQuery({
    queryKey: ['problems', 'summary'],
    queryFn: api.getProblemSummary,
    enabled,
    refetchInterval: LIVE_FALLBACK_MS,
  });

  const badges: Record<string, NavBadge | undefined> = {};
  if (devices) {
    const { count, critical } = devicesNeedingAttention(devices);
    if (count > 0) {
      badges['/devices'] = { count, tone: critical ? 'error' : 'warning', title: `${count} device${count === 1 ? '' : 's'} need${count === 1 ? 's' : ''} attention` };
    }
  }
  if (problems) {
    const count = problems.critical + problems.warning;
    if (count > 0) {
      badges['/problems'] = { count, tone: problems.critical > 0 ? 'error' : 'warning', title: `${count} open problem${count === 1 ? '' : 's'}, not acknowledged` };
    }
  }
  if (ids) {
    const open = ids.openCritical + ids.openWarning;
    if (open > 0) {
      badges['/security'] = { count: open, tone: ids.openCritical > 0 ? 'error' : 'warning', title: `${open} open incident${open === 1 ? '' : 's'} (critical or warning, not acknowledged)` };
    }
  }
  return badges;
}
