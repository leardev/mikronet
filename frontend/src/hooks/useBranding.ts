import { useQuery } from '@tanstack/react-query';
import { api } from '../api';

export const DEFAULT_INSTANCE_NAME = 'MikroNet';

/** The name this installation goes by. Readable before sign-in; changes rarely, so it is fetched once. */
export function useInstanceName(): string {
  const { data } = useQuery({
    queryKey: ['branding'],
    queryFn: api.getBranding,
    staleTime: Infinity,
  });
  return data?.instanceName || DEFAULT_INSTANCE_NAME;
}
