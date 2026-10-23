import { useEffect, useState } from 'react';

/*
 * Live-view helpers. The backend polls the router every 5 s, so every number and chart would
 * otherwise jump once per poll. Time charts therefore scroll continuously a little behind real
 * time, so the line grows at the right edge as data arrives instead of the whole chart snapping
 * left. (Numbers: see LiveNumber in components/ui.)
 */

/**
 * A [start, end] window of `rangeMs` that slides with the clock, ending `lagMs` before now.
 * The lag hides the poll delay: data for the right edge has always arrived already, so the line
 * reaches the edge instead of stopping short and jumping. Ticks roughly once per pixel of a
 * ~600 px chart, and pauses while the tab is hidden.
 */
export function useLiveWindow(rangeMs: number, lagMs: number): [number, number] {
  const [now, setNow] = useState(() => Date.now());
  const stepMs = Math.min(5_000, Math.max(250, rangeMs / 600));

  useEffect(() => {
    const id = window.setInterval(() => {
      if (!document.hidden) setNow(Date.now());
    }, stepMs);
    return () => window.clearInterval(id);
  }, [stepMs]);

  const end = now - lagMs;
  return [end - rangeMs, end];
}

/**
 * Prepares bucketed rate points for a time axis. The API only returns buckets that had traffic,
 * so idle stretches are filled with zeros instead of drawn as a ramp between two busy buckets,
 * and the newest bucket is dropped while it is still filling (it would read low and dip).
 */
export function toLiveSeries<T extends { t: number }>(points: T[], bucketMs: number, zero: (t: number) => T, now = Date.now()): T[] {
  const complete = points.filter(p => p.t + bucketMs <= now);
  const out: T[] = [];
  for (let i = 0; i < complete.length; i++) {
    const p = complete[i];
    const prev = out[out.length - 1];
    if (prev && p.t - prev.t > bucketMs * 1.5) {
      // Drop to zero right after the last busy bucket and rise from zero right before the next
      out.push(zero(prev.t + bucketMs));
      if (p.t - bucketMs > prev.t + bucketMs) out.push(zero(p.t - bucketMs));
    }
    out.push(p);
  }
  return out;
}
