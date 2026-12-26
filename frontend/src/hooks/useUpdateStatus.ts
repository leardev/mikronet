import { useQuery } from '@tanstack/react-query';
import { api } from '../api';

export const UPDATE_STATUS_KEY = ['app-updates'];

/**
 * Whether GitHub has a newer MikroNet release than the server runs (admins only). Not to be confused
 * with `useNewVersionAvailable`: the server was updated already and only this page is old.
 */
export function useUpdateStatus(enabled = true) {
  return useQuery({
    queryKey: UPDATE_STATUS_KEY,
    queryFn: api.getUpdateStatus,
    enabled,
    // The server asks GitHub every 6 hours
    refetchInterval: 30 * 60_000,
  });
}
