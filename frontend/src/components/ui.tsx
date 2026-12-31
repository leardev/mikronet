/* eslint-disable react-refresh/only-export-components */
import { useEffect, useId, useRef, useState, useSyncExternalStore, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { mdiChevronUp, mdiChevronDown, mdiChevronLeft, mdiChevronRight, mdiMagnify, mdiClose, mdiInformationOutline, mdiAlert, mdiAlertOctagon, mdiCheckCircle } from '@mdi/js';
import { Link } from 'react-router';
import { MdiIcon } from './MdiIcon';
import styles from './ui.module.css';
import { formatDeviceType as _formatDeviceType, deviceTypeIconPath } from '../deviceTypes';

// Re-export so existing imports from ui.tsx keep working
export const formatDeviceType = _formatDeviceType;

/* ---- Device Type Icon ---- */
export function DeviceTypeIcon({ deviceType, size = 14, className }: { deviceType: string; size?: number; className?: string }) {
  return <MdiIcon path={deviceTypeIconPath(deviceType)} size={size} className={className} />;
}

/* ---- Stat Card ---- */
/** A key figure. With `to`, the whole tile links to where the figure comes from. */
export function StatCard({ label, value, trend, hint, to }: {
  label: string;
  value: ReactNode;
  trend?: { direction: 'up' | 'down' | 'neutral'; text: string };
  /** Small context under the label, e.g. which devices are offline */
  hint?: ReactNode;
  to?: string;
}) {
  const body = (
    <>
      <div className={styles.statValue}>{value}</div>
      <div className={styles.statLabel}>{label}</div>
      {hint != null && <div className={styles.statHint}>{hint}</div>}
      {trend && (
        <div className={`${styles.statTrend} ${styles[`trend-${trend.direction}`]}`}>
          {trend.direction === 'up' ? '↑' : trend.direction === 'down' ? '↓' : '—'} {trend.text}
        </div>
      )}
    </>
  );
  return to
    ? <Link to={to} className={`${styles.statCard} ${styles.statCardLink}`}>{body}</Link>
    : <div className={styles.statCard}>{body}</div>;
}

/* ---- Live Number ---- */
/**
 * A polled number. It shows only real values — no counting through made-up in-between ones —
 * and briefly fades in when the shown text changes, so an update is noticeable but calm.
 * Tabular digits keep its width steady.
 */
export function LiveNumber({ value, format = (v) => String(Math.round(v)) }: {
  value: number;
  format?: (value: number) => string;
}) {
  const text = format(value);
  // The first value just appears; only later changes get the fade
  const [initial] = useState(text);
  return (
    <span className={styles.liveNumber}>
      <span key={text} className={text !== initial ? styles.liveNumberChanged : undefined}>{text}</span>
    </span>
  );
}

/* ---- Status Badge ---- */
export type BadgeVariant = 'success' | 'warning' | 'error' | 'info' | 'muted';

export function StatusBadge({ status, variant, icon, title, iconOnly }: {
  status: string;
  /** Overrides the colour derived from the status text */
  variant?: BadgeVariant;
  /** An icon instead of the dot, so the state never relies on colour alone */
  icon?: string;
  title?: string;
  /** Show only the icon; the text stays available to screen readers */
  iconOnly?: boolean;
}) {
  const s = status.toLowerCase();
  const v = variant ?? (
    s === 'online' || s === 'connected' ? 'success' :
    s === 'warning' || s === 'pending' ? 'warning' :
    s === 'error' || s === 'offline' ? 'error' :
    s === 'updating' ? 'info' : 'muted');

  return (
    <span className={`${styles.badge} ${styles[`badge-${v}`]} ${iconOnly ? styles.badgeIconOnly : ''}`} title={title}>
      {icon ? <MdiIcon path={icon} size={12} /> : <span className={styles.badgeDot} />}
      {iconOnly ? <span className="sr-only">{status}</span> : status}
    </span>
  );
}

/* ---- Card ---- */

/* ---- Source Badge ---- */
export function SourceBadge({ source }: { source: string }) {
  const variant = source === 'UniFi' ? 'unifi' : source === 'TP-Link' ? 'tplink' : 'mikrotik';
  return (
    <span className={`${styles.sourceBadge} ${styles[`source-${variant}`]}`}>{source}</span>
  );
}

/** `fill` takes the free height of a flex column page; the body is then a flex column too. */
export function Card({ title, actions, fill, scroll, className, testId, children }: {
  title?: ReactNode;
  actions?: ReactNode;
  fill?: boolean;
  /** In a height-bounded card, keep the header in place and scroll only the body */
  scroll?: boolean;
  className?: string;
  testId?: string;
  children: ReactNode;
}) {
  return (
    <div className={[styles.card, fill && styles.cardFill, scroll && styles.cardScroll, className].filter(Boolean).join(' ')} data-testid={testId}>
      {(title || actions) && (
        <div className={styles.cardHeader}>
          <span>{title}</span>
          {actions && <div className={styles.cardActions}>{actions}</div>}
        </div>
      )}
      <div className={styles.cardBody}>{children}</div>
    </div>
  );
}

/* ---- Button ---- */
export function Button({
  variant = 'primary',
  size = 'default',
  className,
  children,
  ...props
}: {
  variant?: 'primary' | 'secondary' | 'danger';
  size?: 'small' | 'default' | 'large';
  children: ReactNode;
} & React.ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button className={`${styles.btn} ${styles[`btn-${variant}`]} ${styles[`btn-${size}`]} ${className ?? ''}`} {...props}>
      {children}
    </button>
  );
}

/* ---- Icon Button ---- */
export function IconButton({
  icon,
  label,
  danger,
  iconSize = 16,
  className,
  ...props
}: {
  icon: string;
  label: string;
  danger?: boolean;
  iconSize?: number;
} & Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, 'children'>) {
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      className={`${styles.iconBtn} ${danger ? styles.iconBtnDanger : ''} ${className ?? ''}`}
      {...props}
    >
      <MdiIcon path={icon} size={iconSize} />
    </button>
  );
}

/* ---- Pagination ---- */
export function Pagination({
  page,
  totalPages,
  onChange,
  summary,
  compact,
}: {
  page: number;
  totalPages: number;
  onChange: (page: number) => void;
  summary?: ReactNode;
  /** Small variant for card headers: no top spacing, "2/5" label */
  compact?: boolean;
}) {
  const pages = Math.max(1, totalPages);
  return (
    <div className={`${styles.pager} ${compact ? '' : styles.pagerFooter}`}>
      <IconButton icon={mdiChevronLeft} label="Previous page" disabled={page <= 1} onClick={() => onChange(page - 1)} />
      <span>
        {compact ? `${page}/${pages}` : `Page ${page} of ${pages}`}
        {summary != null && <> · {summary}</>}
      </span>
      <IconButton icon={mdiChevronRight} label="Next page" disabled={page >= pages} onClick={() => onChange(page + 1)} />
    </div>
  );
}

/* ---- Toggle Switch ---- */
export function Toggle({
  checked,
  onChange,
  onClick,
  className,
  ...props
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
} & Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, 'onChange' | 'children' | 'role'>) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      className={`${styles.toggle} ${checked ? styles.toggleOn : ''} ${className ?? ''}`}
      onClick={e => { onClick?.(e); onChange(!checked); }}
      {...props}
    />
  );
}

/* ---- Filter Chip ---- */
export function FilterChip({
  active,
  color,
  className,
  children,
  ...props
}: {
  active?: boolean;
  /** Accent used for the active border/text (e.g. a category colour) */
  color?: string;
  children: ReactNode;
} & React.ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button
      type="button"
      aria-pressed={active}
      className={`${styles.filterChip} ${active ? styles.filterChipActive : ''} ${className ?? ''}`}
      style={active && color ? { borderColor: color, color } : undefined}
      {...props}
    >
      {children}
    </button>
  );
}

/* ---- Tabs ---- */
export interface TabItem<T extends string> {
  id: T;
  label: ReactNode;
  icon?: string;
  count?: number;
  /** Tints the icon (the icon itself should also change, so colour is not the only signal) */
  tone?: 'warning' | 'error';
  /** Extra text for screen readers, e.g. ", 2 issues" */
  srText?: string;
}

export function Tabs<T extends string>({
  items,
  value,
  onChange,
  size = 'default',
  trailing,
}: {
  items: readonly TabItem<T>[];
  value: T | null;
  onChange: (id: T) => void;
  size?: 'small' | 'default';
  /** Content aligned to the right end of the tab bar */
  trailing?: ReactNode;
}) {
  const listRef = useTabListOverflow(value);
  return (
    <div className={`${styles.tabs} ${size === 'small' ? styles.tabsSmall : ''}`}>
      <div className={styles.tabList} role="tablist" ref={listRef}>
        {items.map(item => (
          <button
            key={item.id}
            type="button"
            role="tab"
            aria-selected={value === item.id}
            className={`${styles.tab} ${value === item.id ? styles.tabActive : ''}`}
            onClick={() => onChange(item.id)}
          >
            {item.icon && <MdiIcon path={item.icon} size={size === 'small' ? 13 : 14} className={item.tone ? styles[`tabTone-${item.tone}`] : undefined} />}
            {item.label}
            {item.count != null && <span className={styles.tabCount}>{item.count}</span>}
            {item.srText && <span className="sr-only">{item.srText}</span>}
          </button>
        ))}
      </div>
      {trailing && <div className={styles.tabsTrailing}>{trailing}</div>}
    </div>
  );
}

/** Pages that belong together, shown as tabs. Real links, so they open in a new tab and work with Back. */
export function TabLinks({ items, value, 'aria-label': label }: {
  items: readonly { to: string; label: string; icon?: string }[];
  /** The `to` of the current page */
  value: string | null;
  'aria-label': string;
}) {
  const listRef = useTabListOverflow(value);
  return (
    <nav className={styles.tabs} aria-label={label}>
      <div className={styles.tabList} ref={listRef}>
        {items.map(item => (
          <Link
            key={item.to}
            to={item.to}
            aria-current={value === item.to ? 'page' : undefined}
            className={`${styles.tab} ${styles.tabLink} ${value === item.to ? styles.tabActive : ''}`}
          >
            {item.icon && <MdiIcon path={item.icon} size={14} />}
            {item.label}
          </Link>
        ))}
      </div>
    </nav>
  );
}

/**
 * Marks a scrolling tab list whose last tabs are cut off (`data-overflow-end`, faded on mobile), and
 * brings the active tab into view when it changes.
 */
function useTabListOverflow(active: unknown) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const update = () => {
      el.dataset.overflowEnd = String(el.scrollLeft + el.clientWidth < el.scrollWidth - 2);
    };
    update();
    el.addEventListener('scroll', update, { passive: true });
    const observer = new ResizeObserver(update);
    observer.observe(el);
    return () => {
      el.removeEventListener('scroll', update);
      observer.disconnect();
    };
  }, []);
  useEffect(() => {
    const el = ref.current;
    const tab = el?.querySelector<HTMLElement>('[aria-selected="true"], [aria-current="page"]');
    if (!el || !tab || el.scrollWidth <= el.clientWidth) return;
    // Scroll the list only, never the page
    const left = tab.getBoundingClientRect().left - el.getBoundingClientRect().left + el.scrollLeft;
    if (left < el.scrollLeft || left + tab.offsetWidth > el.scrollLeft + el.clientWidth) {
      el.scrollTo({ left: Math.max(0, left - 16) });
    }
  }, [active]);
  return ref;
}

/* ---- Segmented Control ---- */
export function SegmentedControl<T extends string | number | null>({
  options,
  value,
  onChange,
  'aria-label': ariaLabel,
}: {
  options: readonly { value: T; label: ReactNode }[];
  value: T;
  onChange: (value: T) => void;
  'aria-label'?: string;
}) {
  return (
    <div className={styles.segmented} role="radiogroup" aria-label={ariaLabel}>
      {options.map(o => (
        <button
          key={String(o.value)}
          type="button"
          role="radio"
          aria-checked={value === o.value}
          className={`${styles.segment} ${value === o.value ? styles.segmentActive : ''}`}
          onClick={() => onChange(o.value)}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

/* ---- Search Input ---- */
export function SearchInput({
  value,
  onChange,
  loading,
  className,
  ...props
}: {
  value: string;
  onChange: (value: string) => void;
  loading?: boolean;
  className?: string;
} & Omit<React.InputHTMLAttributes<HTMLInputElement>, 'value' | 'onChange' | 'className' | 'type'>) {
  return (
    <div className={`${styles.searchWrap} ${className ?? ''}`}>
      <MdiIcon path={mdiMagnify} size={14} className={styles.searchIcon} />
      <input
        type="search"
        className={styles.searchInput}
        value={value}
        onChange={e => onChange(e.target.value)}
        {...props}
      />
      {loading && <span className={styles.searchSpinner} />}
      {value && !loading && (
        <button type="button" className={styles.searchClear} onClick={() => onChange('')} aria-label="Clear search">
          <MdiIcon path={mdiClose} size={12} />
        </button>
      )}
    </div>
  );
}

/* ---- Input ---- */
export function Input({ label, error, hint, ...props }: { label?: string; error?: string; hint?: ReactNode } & React.InputHTMLAttributes<HTMLInputElement>) {
  const generatedId = useId();
  const id = props.id ?? generatedId;
  const hintId = `${id}-hint`;
  return (
    <div className={styles.formGroup}>
      {label && <label className={styles.formLabel} htmlFor={id}>{label}</label>}
      <input
        id={id}
        className={`${styles.input} ${error ? styles.inputError : ''}`}
        aria-invalid={error ? true : undefined}
        aria-describedby={hint || error ? hintId : undefined}
        {...props}
      />
      {error ? <span id={hintId} className={styles.formError}>{error}</span> : hint && <span id={hintId} className={styles.formHint}>{hint}</span>}
    </div>
  );
}

/* ---- Textarea ---- */
export function Textarea({ label, error, hint, ...props }: { label?: string; error?: string; hint?: ReactNode } & React.TextareaHTMLAttributes<HTMLTextAreaElement>) {
  const generatedId = useId();
  const id = props.id ?? generatedId;
  const hintId = `${id}-hint`;
  return (
    <div className={styles.formGroup}>
      {label && <label className={styles.formLabel} htmlFor={id}>{label}</label>}
      <textarea
        id={id}
        className={`${styles.input} ${styles.textarea} ${error ? styles.inputError : ''}`}
        aria-invalid={error ? true : undefined}
        aria-describedby={hint || error ? hintId : undefined}
        {...props}
      />
      {error ? <span id={hintId} className={styles.formError}>{error}</span> : hint && <span id={hintId} className={styles.formHint}>{hint}</span>}
    </div>
  );
}

/* ---- Notice ---- */
const NOTICE_ICON = { info: mdiInformationOutline, success: mdiCheckCircle, warning: mdiAlert, error: mdiAlertOctagon } as const;

/** An inline strip with an icon, a title, body text and actions. Errors are announced (`role="alert"`). */
export function Notice({ tone = 'info', title, children, actions, className, icon }: {
  tone?: 'info' | 'success' | 'warning' | 'error';
  title?: ReactNode;
  children?: ReactNode;
  actions?: ReactNode;
  className?: string;
  icon?: string;
}) {
  return (
    <div className={`${styles.notice} ${styles[`notice-${tone}`]} ${className ?? ''}`} role={tone === 'error' ? 'alert' : 'status'}>
      <MdiIcon path={icon ?? NOTICE_ICON[tone]} size={16} className={styles.noticeIcon} />
      <div className={styles.noticeContent}>
        {title && <div className={styles.noticeTitle}>{title}</div>}
        {children && <div className={styles.noticeBody}>{children}</div>}
        {actions && <div className={styles.noticeActions}>{actions}</div>}
      </div>
    </div>
  );
}

/* ---- Select ---- */
export function Select({ label, size = 'default', className, children, ...props }: { label?: string; size?: 'small' | 'default' } & Omit<React.SelectHTMLAttributes<HTMLSelectElement>, 'size'>) {
  const generatedId = useId();
  const id = props.id ?? generatedId;
  const select = (
    <select id={id} className={`${styles.input} ${size === 'small' ? styles.inputSmall : ''} ${className ?? ''}`} {...props}>{children}</select>
  );
  if (!label) return select;
  return (
    <div className={styles.formGroup}>
      <label className={styles.formLabel} htmlFor={id}>{label}</label>
      {select}
    </div>
  );
}

/* ---- Number Stepper ---- */
export function NumberStepper({
  value,
  onChange,
  min,
  max,
  placeholder,
  className,
  size = 'default',
  'aria-label': ariaLabel,
}: {
  value: number | '';
  onChange: (value: number | '') => void;
  min?: number;
  max?: number;
  placeholder?: string;
  className?: string;
  /** `small` matches the 28px toolbar controls */
  size?: 'small' | 'default';
  'aria-label'?: string;
}) {
  function step(delta: number) {
    let next = (typeof value === 'number' ? value : min ?? 0) + delta;
    if (min != null) next = Math.max(min, next);
    if (max != null) next = Math.min(max, next);
    onChange(next);
  }

  function handleInput(raw: string) {
    if (raw === '') { onChange(''); return; }
    const n = Number(raw);
    if (!Number.isNaN(n)) onChange(n);
  }

  return (
    <div className={`${styles.stepperWrap} ${size === 'small' ? styles.stepperSmall : ''} ${className ?? ''}`}>
      <input
        type="number"
        className={styles.stepperInput}
        min={min}
        max={max}
        placeholder={placeholder}
        value={value}
        aria-label={ariaLabel}
        onChange={e => handleInput(e.target.value)}
      />
      <div className={styles.stepperSpinners}>
        <button type="button" className={styles.spinBtn} tabIndex={-1} onClick={() => step(1)} aria-label="Increase">
          <MdiIcon path={mdiChevronUp} size={10} />
        </button>
        <button type="button" className={styles.spinBtn} tabIndex={-1} onClick={() => step(-1)} aria-label="Decrease">
          <MdiIcon path={mdiChevronDown} size={10} />
        </button>
      </div>
    </div>
  );
}

/* ---- Modal ---- */
const FOCUSABLE = 'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

/**
 * Dialog with a scrolling body (header and footer stay visible), Escape to close, focus moved in on open,
 * kept inside while open and returned to the trigger on close. Rendered into the document body: inside a sticky
 * panel, the top bar would stay above it.
 */
export function Modal({ open, onClose, title, children, footer, className, size = 'default' }: {
  open: boolean;
  onClose: () => void;
  title: string;
  children: ReactNode;
  footer?: ReactNode;
  className?: string;
  size?: 'default' | 'wide';
}) {
  const ref = useRef<HTMLDivElement>(null);
  const onCloseRef = useRef(onClose);
  useEffect(() => { onCloseRef.current = onClose; });

  useEffect(() => {
    if (!open) return;
    const previous = document.activeElement as HTMLElement | null;
    const dialog = ref.current;
    // Focus the first form control, else the dialog itself
    const first = dialog?.querySelector<HTMLElement>('input:not([disabled]), select:not([disabled]), textarea:not([disabled])')
      ?? dialog?.querySelector<HTMLElement>(FOCUSABLE);
    (first ?? dialog)?.focus({ preventScroll: true });
    function onKey(e: KeyboardEvent) {
      if (e.key === 'Escape') {
        e.stopPropagation();
        onCloseRef.current();
        return;
      }
      if (e.key !== 'Tab' || !dialog) return;
      const items = [...dialog.querySelectorAll<HTMLElement>(FOCUSABLE)].filter(el => el.offsetParent !== null);
      if (items.length === 0) return;
      const [head, tail] = [items[0], items[items.length - 1]];
      if (e.shiftKey && document.activeElement === head) { e.preventDefault(); tail.focus(); }
      else if (!e.shiftKey && document.activeElement === tail) { e.preventDefault(); head.focus(); }
    }
    document.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('keydown', onKey);
      previous?.focus?.({ preventScroll: true });
    };
  }, [open]);

  // A click counts as "outside" only when it also started there: selecting text in a field and letting go
  // outside the dialog must not throw the form away
  const pressedOutside = useRef(false);

  if (!open) return null;
  return createPortal(
    <div
      className={styles.overlay}
      data-modal
      onMouseDown={(e) => { pressedOutside.current = e.target === e.currentTarget; }}
      onClick={(e) => {
        // A dialog may be rendered inside something clickable
        e.stopPropagation();
        if (pressedOutside.current && e.target === e.currentTarget) onClose();
      }}
    >
      <div
        ref={ref}
        tabIndex={-1}
        className={`${styles.modal} ${size === 'wide' ? styles.modalWide : ''} ${className ?? ''}`}
        role="dialog"
        aria-modal="true"
        aria-label={title}
      >
        <div className={styles.modalHeader}>{title}</div>
        <div className={styles.modalBody}>{children}</div>
        {footer && <div className={styles.modalFooter}>{footer}</div>}
      </div>
    </div>,
    document.body,
  );
}

/** Asks before something is deleted; the body says what is lost. */
export function ConfirmModal({ open, title, confirmLabel, pendingLabel = 'Deleting…', pending, error, onConfirm, onClose, children }: {
  open: boolean;
  title: string;
  /** Verb and object, like "Delete rule" */
  confirmLabel: string;
  pendingLabel?: string;
  pending?: boolean;
  /** Why the last try failed, unless a toast says so */
  error?: string;
  onConfirm: () => void;
  onClose: () => void;
  children: ReactNode;
}) {
  return (
    <Modal
      open={open}
      onClose={onClose}
      title={title}
      footer={<>
        <Button variant="secondary" onClick={onClose}>Cancel</Button>
        <Button variant="danger" disabled={pending} onClick={onConfirm}>{pending ? pendingLabel : confirmLabel}</Button>
      </>}
    >
      <div className={styles.confirmText}>{children}</div>
      {error && <Notice tone="error">{error}</Notice>}
    </Modal>
  );
}

/* ---- Skeleton Loading ----
 * A skeleton stands in for content inside the frame that content uses once loaded: a table or chart skeleton
 * goes inside its Card (it has no frame of its own), stat card skeletons into the page's stat grid, and
 * blocks of one page keep that page's gaps, so nothing jumps when the data arrives. The shapes are hidden from
 * screen readers; while any is on screen, one LoadingAnnouncer (in the layout) says "Loading…" once. */
let skeletonsShown = 0;
const skeletonListeners = new Set<() => void>();
const countSkeleton = (delta: number) => { skeletonsShown += delta; skeletonListeners.forEach(l => l()); };
const subscribeSkeletons = (onChange: () => void) => { skeletonListeners.add(onChange); return () => { skeletonListeners.delete(onChange); }; };
const anySkeletonShown = () => skeletonsShown > 0;

/** The page's one polite "Loading…" for screen readers, while any skeleton block is shown. */
export function LoadingAnnouncer() {
  const loading = useSyncExternalStore(subscribeSkeletons, anySkeletonShown);
  return <span role="status" className={styles.busyAnnouncer}>{loading ? 'Loading…' : ''}</span>;
}

export function Skeleton({ width, height = 14, style }: { width?: string | number; height?: string | number; style?: React.CSSProperties }) {
  return <div className={styles.skeleton} style={{ width, height, ...style }} aria-hidden="true" />;
}

function SkeletonBlock({ className, style, children }: { className?: string; style?: React.CSSProperties; children: ReactNode }) {
  useEffect(() => { countSkeleton(1); return () => countSkeleton(-1); }, []);
  return <div className={`${styles.skeletonBlock} ${className ?? ''}`} style={style} aria-hidden="true">{children}</div>;
}

/**
 * A table's rows (36px header, 40px rows, as the tables have) without a frame: put it inside the table's Card.
 * On phones, where the pages show lists, each row takes the list rows' shape: title, line under it, value.
 */
export function SkeletonTable({ cols = 5, rows = 6 }: { cols?: number; rows?: number }) {
  // Bar widths vary by column; heights (and the phone shape) come from the stylesheet
  const cells = (header: boolean) => Array.from({ length: cols }, (_, i) => (
    <span key={i} className={styles.skeletonCell}>
      <span className={styles.skeleton} style={{ '--bar-width': header || i > 0 ? `${40 + ((i * 17 + 13) % 30)}%` : '60%' } as React.CSSProperties} />
    </span>
  ));
  return (
    <SkeletonBlock className={styles.skeletonTable}>
      <div className={styles.skeletonTableHeader}>{cells(true)}</div>
      {Array.from({ length: rows }, (_, i) => <div key={i} className={styles.skeletonTableRow}>{cells(false)}</div>)}
    </SkeletonBlock>
  );
}

/**
 * Stat card placeholders with the stat cards' frame, label and value lines (so they are as high as the cards).
 * On phones the strip's tiles all take the tallest one's height, which usually has a second line (a hint or
 * a wrapped value), so there the placeholders have one more line.
 * `className` is the page's own stat grid (with its gap).
 */
export function SkeletonStatRow({ count = 4, className }: { count?: number; className?: string }) {
  return (
    <SkeletonBlock className={className ?? styles.skeletonStatRow}>
      {Array.from({ length: count }, (_, i) => (
        <div key={i} className={`${styles.statCard} ${styles.skeletonStatCard}`}>
          <div className={styles.statLabel}><Skeleton width="55%" height="1lh" style={LINE_BAR} /></div>
          <div className={styles.statValue}><Skeleton width="40%" height="1lh" style={LINE_BAR} /></div>
          <div className={`${styles.statHint} ${styles.skeletonStatHint}`}><Skeleton width="35%" height="1lh" style={LINE_BAR} /></div>
        </div>
      ))}
    </SkeletonBlock>
  );
}

/** A bar as high as a line of text, drawn thinner inside it */
const LINE_BAR: React.CSSProperties = { paddingBlock: '0.15lh', backgroundClip: 'content-box', boxSizing: 'border-box' };

export function SkeletonChart({ height = 200 }: { height?: number | string }) {
  return (
    <SkeletonBlock style={typeof height === 'string' ? { height } : undefined}>
      <Skeleton width="100%" height={height} style={{ borderRadius: 'var(--radius-md)' }} />
    </SkeletonBlock>
  );
}

/** A page whose content isn't known yet (its code or the sign-in is still loading): a title, then one card. */
export function SkeletonPage() {
  return (
    <div className={styles.skeletonPage}>
      <Skeleton width={220} height={28} />
      <Card><SkeletonChart height={320} /></Card>
    </div>
  );
}

export function EmptyState({ icon, title, description, children, compact }: {
  icon: ReactNode;
  title: string;
  description?: ReactNode;
  /** Actions or extra details under the description */
  children?: ReactNode;
  /** Less padding, for empty states inside a card section */
  compact?: boolean;
}) {
  return (
    <div className={`${styles.emptyState} ${compact ? styles.emptyCompact : ''}`}>
      <div className={styles.emptyIcon}>{icon}</div>
      <div className={styles.emptyTitle}>{title}</div>
      {description && <div className={styles.emptyDesc}>{description}</div>}
      {children && <div className={styles.emptyActions}>{children}</div>}
    </div>
  );
}

/** The keyboard way to open a table row that is clickable as a whole; goes around the row's name. */
export function RowButton({ className, onClick, ...props }: React.ButtonHTMLAttributes<HTMLButtonElement>) {
  return <button type="button" className={`${styles.rowButton} ${className ?? ''}`} onClick={(e) => { e.stopPropagation(); onClick?.(e); }} {...props} />;
}

/** In place of the content when it couldn't be fetched: an empty state would blame the setup. */
export function LoadError({ what, error, onRetry }: {
  /** What is missing, like "clients" */
  what: string;
  error: Error;
  onRetry: () => void;
}) {
  return (
    <div role="alert">
      <EmptyState icon={<MdiIcon path={mdiAlert} size={24} />} title={`Couldn't load ${what}`} description={error.message}>
        <Button size="small" variant="secondary" onClick={onRetry}>Try again</Button>
      </EmptyState>
    </div>
  );
}
