import { useEffect, useSyncExternalStore } from 'react';

/*
 * Pausing live updates, so rows don't move while someone reads them. One flag for the app, because the
 * live-event listeners outside the page have to hold back too. It ends when the page that set it is left.
 */
let paused = false;
const listeners = new Set<() => void>();

export function isLivePaused(): boolean {
  return paused;
}

export function setLivePaused(next: boolean) {
  if (paused === next) return;
  paused = next;
  listeners.forEach(l => l());
}

/** Calls `listener` whenever live updates are paused or resumed, until the returned function is called. */
export function onLivePauseChange(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

/** Whether the page's live updates are paused. Use it in the page that shows the pause button. */
export function useLivePaused(): boolean {
  const value = useSyncExternalStore(onLivePauseChange, isLivePaused);
  useEffect(() => () => setLivePaused(false), []);
  return value;
}
