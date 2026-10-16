import { useEffect, useState } from 'react';

const POLL_INTERVAL_MS = 5 * 60 * 1000;

/** True once the server is serving a different frontend build than the one currently loaded. */
export function useNewVersionAvailable(): boolean {
  const [available, setAvailable] = useState(false);

  useEffect(() => {
    if (import.meta.env.DEV || available) return;

    let cancelled = false;
    const check = async () => {
      try {
        const res = await fetch('/version.json', { cache: 'no-store' });
        if (!res.ok) return;
        const { buildId } = (await res.json()) as { buildId?: string };
        if (!cancelled && buildId && buildId !== __BUILD_ID__) setAvailable(true);
      } catch {
        // Offline or transient error — try again on the next tick
      }
    };
    const onVisible = () => { if (document.visibilityState === 'visible') check(); };

    check();
    const id = window.setInterval(check, POLL_INTERVAL_MS);
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      cancelled = true;
      window.clearInterval(id);
      document.removeEventListener('visibilitychange', onVisible);
    };
  }, [available]);

  return available;
}
