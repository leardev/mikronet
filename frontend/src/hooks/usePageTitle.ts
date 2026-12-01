import { useEffect, useSyncExternalStore } from 'react';

/* A page can put its own name in front of the section in the browser tab ("Main Router · Devices · …"). */
let override: string | null = null;
const listeners = new Set<() => void>();

function set(value: string | null) {
  override = value;
  listeners.forEach(l => l());
}

export function usePageTitle(title: string | null | undefined): void {
  useEffect(() => {
    set(title ?? null);
    return () => set(null);
  }, [title]);
}

export function usePageTitleOverride(): string | null {
  return useSyncExternalStore(
    (cb) => { listeners.add(cb); return () => { listeners.delete(cb); }; },
    () => override,
    () => null,
  );
}
