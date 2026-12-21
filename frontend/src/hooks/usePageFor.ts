import { useCallback, useState } from 'react';

/** A page number that starts over at 1 whenever `resetKey` changes. */
export function usePageFor(resetKey: string): [number, (page: number) => void] {
  const [state, setState] = useState({ key: resetKey, page: 1 });
  const setPage = useCallback((page: number) => setState({ key: resetKey, page }), [resetKey]);
  return [state.key === resetKey ? state.page : 1, setPage];
}
