import { useQuery } from '@tanstack/react-query';
import { api } from '../../api';

export const SETUP_STATE_KEY = ['setup-state'];

/** The guided setup's state; only admins can read it, so it isn't asked for otherwise. */
export function useSetupState(enabled: boolean) {
  return useQuery({ queryKey: SETUP_STATE_KEY, queryFn: api.getSetupState, enabled, staleTime: 60_000 });
}
