import { useState } from 'react';

export type SortDir = 'asc' | 'desc';

/**
 * Sort state for a table with sortable headers. Clicking the sorted column flips the direction; another
 * column starts in `firstDir(key)` (as a rule: text ascending, numbers descending).
 */
export function useTableSort<K extends string>(initialKey: K, initialDir: SortDir, firstDir: (key: K) => SortDir) {
  const [sort, set] = useState<{ key: K; dir: SortDir }>({ key: initialKey, dir: initialDir });
  const toggleSort = (key: K) =>
    set(s => (s.key === key ? { key, dir: s.dir === 'asc' ? 'desc' : 'asc' } : { key, dir: firstDir(key) }));
  /** Sorts by `key`, keeping the direction unless one is given. */
  const setSort = (key: K, dir?: SortDir) => set(s => ({ key, dir: dir ?? s.dir }));
  return { sortKey: sort.key, sortDir: sort.dir, toggleSort, setSort };
}
