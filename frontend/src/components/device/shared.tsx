/* eslint-disable react-refresh/only-export-components */
/* Shared pieces of the device pages: fingerprint, usage bar, live ages, freshness, area states. */
import { useEffect, useState, type ReactNode } from 'react';
import { mdiContentCopy, mdiAlert, mdiTimerSand, mdiHelpCircleOutline, mdiChevronRight, mdiChevronDown } from '@mdi/js';
import { MdiIcon } from '../MdiIcon';
import { Card, EmptyState, IconButton, Notice, SkeletonChart, StatusBadge } from '../ui';
import { useToast } from '../../hooks/useToast';
import { useAuth } from '../../hooks/useAuth';
import type { AreaMeta } from '../../api';
import { copyText, formatFingerprint, formatDateTime, secondsSince, STATE_META, type UiState } from './deviceInsights';
import styles from './device.module.css';

export function useIsAdmin(): boolean {
  return useAuth().role === 'admin';
}

/** The current time (ms since the epoch), re-rendering every `ms` so client-side ages keep ticking between polls. */
export function useTick(ms = 10_000): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = setInterval(() => setNow(Date.now()), ms);
    return () => clearInterval(id);
  }, [ms]);
  return now;
}

/** A polled value that fades in briefly when it changes (no counting through in-between values). */
export function LiveText({ text }: { text: string }) {
  const [initial] = useState(text);
  return <span key={text} className={text !== initial ? styles.liveChanged : undefined}>{text}</span>;
}

/* ---- Copy ---- */
export function CopyButton({ text, label = 'Copy', toastText = 'Copied' }: { text: string; label?: string; toastText?: string }) {
  const toast = useToast();
  return (
    <IconButton
      icon={mdiContentCopy}
      label={label}
      iconSize={14}
      onClick={async () => {
        if (await copyText(text)) toast.success(toastText);
        else toast.info('Press Ctrl+C to copy');
      }}
    />
  );
}

/* ---- Fingerprint ---- */
/** SHA-256 as 32 colon pairs in mono: 2 rows of 16 on desktop, 4 rows of 8 on phones. */
export function Fingerprint({ hex, label = 'SHA-256', copy = true }: { hex: string; label?: string; copy?: boolean }) {
  const pairs = formatFingerprint(hex).split(':');
  const rows: string[][] = [];
  for (let i = 0; i < pairs.length; i += 8) rows.push(pairs.slice(i, i + 8));
  return (
    <div className={styles.fingerprint}>
      {label && <span className={styles.fingerprintLabel}>{label}</span>}
      <code className={styles.fingerprintValue} aria-label={`${label} fingerprint ${formatFingerprint(hex)}`}>
        {rows.map((r, i) => <span key={i} className={styles.fingerprintRow}>{r.join(':')}{i < rows.length - 1 ? ':' : ''}</span>)}
      </code>
      {copy && <CopyButton text={formatFingerprint(hex)} label={`Copy ${label} fingerprint`} toastText="Fingerprint copied" />}
    </div>
  );
}

/* ---- Usage bar ---- */
/** A meter with the percentage always written beside it; warning tone from 90 %. */
export function UsageBar({ value, max, label, text, warnAt = 90 }: { value: number; max: number; label: string; text?: string; warnAt?: number }) {
  const pct = max > 0 ? Math.max(0, Math.min(100, (value / max) * 100)) : 0;
  const warn = pct >= warnAt;
  const pctText = `${Math.round(pct)} %`;
  return (
    <span className={styles.usage}>
      <span
        className={styles.usageTrack}
        role="meter"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(pct)}
        aria-valuetext={text ? `${text}, ${pctText}` : pctText}
      >
        <span className={`${styles.usageFill} ${warn ? styles.usageWarn : ''}`} style={{ width: `${pct}%` }} />
      </span>
      {text && <span className={styles.usageText}>{text}</span>}
      <span className={`${styles.usagePct} ${warn ? styles.usagePctWarn : ''}`}>{pctText}</span>
    </span>
  );
}

/* ---- Live ages ---- */
export function formatAgo(iso: string | null | undefined): string {
  if (!iso) return '—';
  const s = (Date.now() - Date.parse(iso)) / 1000;
  if (!Number.isFinite(s)) return '—';
  if (s < 5) return 'just now';
  if (s < 60) return `${Math.floor(s)} s ago`;
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
  return `${Math.floor(s / 86400)} d ago`;
}

export function LiveTimeAgo({ iso }: { iso: string | null | undefined }) {
  useTick(10_000);
  return <>{formatAgo(iso)}</>;
}

/* ---- Freshness ---- */
/** "Updated 40 s ago"; a warning after 2.5 read intervals; "Device offline · last data …". */
export function FreshnessLabel({ updatedAt, intervalSeconds, deviceOnline = true }: { updatedAt: string | null | undefined; intervalSeconds: number; deviceOnline?: boolean }) {
  useTick(10_000);
  if (!updatedAt) return null;
  if (!deviceOnline) {
    return <span className={`${styles.freshness} ${styles.freshnessStale}`} data-testid="freshness">Device offline · last data {formatDateTime(updatedAt)}</span>;
  }
  const stale = (secondsSince(updatedAt) ?? 0) > intervalSeconds * 2.5;
  return stale ? (
    <span className={`${styles.freshness} ${styles.freshnessStale}`} data-testid="freshness" title={`Data may be out of date. MikroNet reads this every ${intervalSeconds} s.`}>
      <MdiIcon path={mdiAlert} size={12} /> Updated {formatAgo(updatedAt)}
      <span className="sr-only">: data may be out of date. MikroNet reads this every {intervalSeconds} s.</span>
    </span>
  ) : (
    <span className={styles.freshness} data-testid="freshness">Updated {formatAgo(updatedAt)}</span>
  );
}

/* ---- State badge ---- */
export function StateBadge({ state, text, title, iconOnly }: { state: UiState; text?: string; title?: string; iconOnly?: boolean }) {
  const m = STATE_META[state];
  return <StatusBadge status={text ?? m.text} variant={m.variant} icon={m.icon} title={title} iconOnly={iconOnly} />;
}

/* ---- Area states ---- */
export interface AreaCopy {
  icon: string;
  name: string;
  waiting: string;
  notConfigured?: [string, string];
  notCollected: [string, string];
  unsupported: [string, string];
  unavailable: string;
}

/**
 * Renders the area's empty / waiting / unavailable / not collected state, or its children when the
 * area has data. A refresh error with older data shows a warning above the data.
 */
export function AreaState({ meta, copy, loading, skeleton, error, onRetry, children, hint }: {
  meta: AreaMeta | undefined;
  copy: AreaCopy;
  loading?: boolean;
  skeleton?: ReactNode;
  error?: unknown;
  onRetry?: () => void;
  children: ReactNode;
  hint?: ReactNode;
}) {
  // While loading: the tab's own stack, with the skeleton inside the frames the loaded content uses
  if (loading && !meta) return <div className={styles.stack}>{skeleton ?? <Card><SkeletonChart height={200} /></Card>}</div>;
  if (error && !meta) {
    return (
      <EmptyState icon={<MdiIcon path={mdiHelpCircleOutline} size={24} />} title={`Couldn't load ${copy.name}`} description={error instanceof Error ? error.message : undefined}>
        {onRetry && <button type="button" className={styles.linkButton} onClick={onRetry}>Try again</button>}
      </EmptyState>
    );
  }
  if (!meta) return null;
  switch (meta.status) {
    case 'waiting':
      return <EmptyState icon={<MdiIcon path={mdiTimerSand} size={24} />} title="Waiting for the first reading" description={copy.waiting} />;
    case 'not_configured':
      return copy.notConfigured
        ? <EmptyState icon={<MdiIcon path={copy.icon} size={24} />} title={copy.notConfigured[0]} description={copy.notConfigured[1]} />
        : <>{children}</>;
    case 'not_collected':
      return <EmptyState icon={<MdiIcon path={copy.icon} size={24} />} title={copy.notCollected[0]} description={copy.notCollected[1]}>{hint}</EmptyState>;
    case 'unsupported':
      return <EmptyState icon={<MdiIcon path={copy.icon} size={24} />} title={copy.unsupported[0]} description={copy.unsupported[1]} />;
    case 'unavailable':
      return (
        <EmptyState icon={<MdiIcon path={mdiHelpCircleOutline} size={24} />} title={copy.unavailable} description={<>
          {meta.reason && <code className={styles.reason}>{meta.reason}</code>}
          <span className={styles.reasonHint}>The menu may be missing on this RouterOS version, or the API user may not read it.</span>
        </>} />
      );
    default:
      return (
        <>
          {meta.lastError && (
            <Notice tone="warning" className={styles.refreshNotice}>
              Couldn't refresh {copy.name}: {meta.lastError.message ?? 'unknown error'}. Showing data from {formatDateTime(meta.updatedAt)}.
            </Notice>
          )}
          {children}
        </>
      );
  }
}

/* ---- Expandable rows (phones) ---- */
/** A name cell button that toggles a details row on phones. */
export function ExpandButton({ expanded, onToggle, children, label }: { expanded: boolean; onToggle: () => void; children: ReactNode; label: string }) {
  return (
    <button type="button" className={styles.expandName} aria-expanded={expanded} onClick={onToggle} aria-label={`${label}, ${expanded ? 'hide' : 'show'} details`}>
      <MdiIcon path={expanded ? mdiChevronDown : mdiChevronRight} size={14} className={styles.expandChevron} />
      <span className={styles.expandText}>{children}</span>
    </button>
  );
}

export function DetailGrid({ items }: { items: [string, ReactNode][] }) {
  return (
    <dl className={styles.detailGrid}>
      {items.map(([k, v]) => (
        <div key={k} className={styles.detailItem}>
          <dt>{k}</dt>
          <dd>{v ?? '—'}</dd>
        </div>
      ))}
    </dl>
  );
}

export function useExpanded(): [Set<string>, (key: string) => void] {
  const [open, setOpen] = useState<Set<string>>(new Set());
  return [open, (key: string) => setOpen(prev => {
    const next = new Set(prev);
    if (next.has(key)) next.delete(key); else next.add(key);
    return next;
  })];
}

/** Scrolls to and briefly highlights the row with `data-item` = `item`. */
export function useHighlight(item: string | null, ready: boolean): void {
  useEffect(() => {
    if (!item || !ready) return;
    const el = document.querySelector<HTMLElement>(`[data-item="${CSS.escape(item)}"]`);
    if (!el) return;
    el.scrollIntoView({ block: 'center', behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
    el.classList.add(styles.highlight);
    const t = setTimeout(() => el.classList.remove(styles.highlight), 2000);
    return () => clearTimeout(t);
  }, [item, ready]);
}
