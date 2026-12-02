import { useEffect, useState } from 'react';

/**
 * Single gate for every /api/v1/icons request.
 *
 * Icons are fetched one by one from upstream favicon services and can take seconds each. Plain
 * <img> tags let a page full of them occupy all six HTTP/1.1 connections the browser allows per
 * origin, so the page's data requests queued behind icons and the UI sat on skeletons — and the
 * icons of pages already left kept loading. Here at most a few icons load at once, everything
 * still waiting is dropped when its component unmounts, and every result (including "no icon")
 * is remembered for the session.
 */

const MAX_CONCURRENT = 3;

type Result = string | null; // object URL, or null when the icon does not exist

interface Job {
  url: string;
  controller: AbortController;
  waiters: number;
  started: boolean;
  promise: Promise<Result>;
  resolve: (r: Result) => void;
}

const results = new Map<string, Result>();
const jobs = new Map<string, Job>();
const queue: Job[] = [];
let active = 0;

function pump() {
  while (active < MAX_CONCURRENT && queue.length > 0) {
    const job = queue.shift()!;
    if (job.waiters === 0) continue; // everyone who wanted it has gone
    job.started = true;
    active++;
    fetch(job.url, { signal: job.controller.signal })
      .then(async res => {
        if (!res.ok) return null;
        const blob = await res.blob();
        return blob.size > 0 ? URL.createObjectURL(blob) : null;
      })
      .then(
        result => {
          results.set(job.url, result);
          job.resolve(result);
        },
        () => {
          // Aborted or network error: not a verdict on the icon, so nothing is remembered
          job.resolve(null);
        },
      )
      .finally(() => {
        if (jobs.get(job.url) === job) jobs.delete(job.url);
        active--;
        pump();
      });
  }
}

/** The settled result for an icon URL, or undefined while it has never finished loading. */
export function cachedIcon(url: string): Result | undefined {
  return results.get(url);
}

/**
 * Loads an icon through the shared queue. The promise resolves with an object URL, or null
 * when the icon does not exist or the request was cancelled. Aborting `signal` withdraws this
 * caller; the download itself is cancelled once nobody is waiting for it.
 */
export function loadIcon(url: string, signal?: AbortSignal): Promise<Result> {
  const settled = results.get(url);
  if (settled !== undefined) return Promise.resolve(settled);

  let job = jobs.get(url);
  if (!job) {
    let resolve!: (r: Result) => void;
    const promise = new Promise<Result>(r => { resolve = r; });
    job = { url, controller: new AbortController(), waiters: 0, started: false, promise, resolve };
    jobs.set(url, job);
    queue.push(job);
  }
  const current = job;
  current.waiters++;

  if (signal) {
    signal.addEventListener('abort', () => {
      current.waiters--;
      if (current.waiters > 0) return;
      // Leave the table first, so a caller arriving right after this starts a fresh request
      // instead of joining one that is being torn down
      if (jobs.get(url) === current) jobs.delete(url);
      if (current.started) current.controller.abort();
      else current.resolve(null); // never started: the queue skips it as well
    }, { once: true });
  }

  pump();
  return current.promise;
}

export type IconState = { status: 'loading' } | { status: 'ok'; src: string } | { status: 'missing' };

/** React binding for {@link loadIcon}: cancels on unmount or when the URL changes. */
export function useIcon(url: string | null): IconState {
  const [state, setState] = useState<{ url: string | null; value: IconState }>(() => ({ url, value: initialState(url) }));

  // A new URL starts from what the cache already knows, without a loading flash for known icons
  let current = state;
  if (state.url !== url) {
    current = { url, value: initialState(url) };
    setState(current);
  }

  useEffect(() => {
    if (!url || current.value.status !== 'loading') return;
    const controller = new AbortController();
    loadIcon(url, controller.signal).then(result => {
      if (controller.signal.aborted) return;
      setState({ url, value: result ? { status: 'ok', src: result } : { status: 'missing' } });
    });
    return () => controller.abort();
  }, [url, current.value.status]);

  return current.value;
}

function initialState(url: string | null): IconState {
  if (!url) return { status: 'missing' };
  const settled = results.get(url);
  if (settled === undefined) return { status: 'loading' };
  return settled ? { status: 'ok', src: settled } : { status: 'missing' };
}

export function iconUrl(domain: string): string {
  return `/api/v1/icons/${encodeURIComponent(domain)}`;
}

/** Bumped when the server's fallback icon changes, so browsers drop week-old cached copies */
const RESOLVE_ICON_VERSION = 2;

export function resolveIconUrl(name: string): string {
  return `/api/v1/icons/resolve/${encodeURIComponent(name).replace(/%2F/gi, '/')}?v=${RESOLVE_ICON_VERSION}`;
}
