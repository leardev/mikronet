import { useEffect, useRef, useState, type ReactNode } from 'react';
import { mdiChevronDown, mdiFilterVariant, mdiSortAscending, mdiSortDescending } from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import { BottomSheet } from './Sheet';
import { Button } from './ui';
import { useIsMobile } from '../hooks/useIsMobile';
import styles from './MobileList.module.css';

/*
 * Mobile replacements for wide tables and filter bars: a list of two-line rows, a sort control that takes
 * the place of sortable column headers, and a "Filters" button that opens the filters in a bottom sheet.
 */

/** A mobile list; `label` names it for screen readers (e.g. "Clients"). */
export function MobileList({ label, children, className }: { label: string; children: ReactNode; className?: string }) {
  return <ul className={`${styles.list} ${className ?? ''}`} aria-label={label}>{children}</ul>;
}

/**
 * One item: title with an optional muted suffix, a second line of secondary facts, and the key figures
 * on the right. Tappable when `onClick` is given.
 */
export function MobileListRow({ leading, title, titleSuffix, subtitle, value, subValue, onClick, active, trailing, actions, children }: {
  /** Status dot, icon or avatar on the left */
  leading?: ReactNode;
  title: ReactNode;
  titleSuffix?: ReactNode;
  subtitle?: ReactNode;
  /** Main figure on the right */
  value?: ReactNode;
  /** Second figure under `value` */
  subValue?: ReactNode;
  onClick?: () => void;
  active?: boolean;
  /** Content after the figures inside the row, e.g. a chevron (not interactive) */
  trailing?: ReactNode;
  /** Buttons beside the row, outside its tap target */
  actions?: ReactNode;
  /** Expanded content shown under the row */
  children?: ReactNode;
}) {
  const body = (
    <>
      {leading && <span className={styles.leading}>{leading}</span>}
      <span className={styles.main}>
        <span className={styles.titleLine}>
          <span className={styles.title}>{title}</span>
          {titleSuffix && <span className={styles.titleSuffix}>{titleSuffix}</span>}
        </span>
        {subtitle && <span className={styles.subtitle}>{subtitle}</span>}
      </span>
      {(value != null || subValue != null) && (
        <span className={styles.figures}>
          {value != null && <span className={styles.value}>{value}</span>}
          {subValue != null && <span className={styles.subValue}>{subValue}</span>}
        </span>
      )}
      {trailing}
    </>
  );
  return (
    <li className={styles.item}>
      <div className={styles.rowWrap}>
      {onClick ? (
        <button
          type="button"
          className={`${styles.row} ${styles.rowTappable} ${active ? styles.rowActive : ''}`}
          onClick={onClick}
          aria-expanded={children !== undefined ? active : undefined}
        >
          {body}
        </button>
      ) : (
        <div className={styles.row}>{body}</div>
      )}
      {actions && <div className={styles.actions}>{actions}</div>}
      </div>
      {children && <div className={styles.expanded}>{children}</div>}
    </li>
  );
}

/** Secondary facts joined with " · ", skipping empty ones. */
export function Facts({ items }: { items: ReactNode[] }) {
  const shown = items.filter((x) => x !== null && x !== undefined && x !== false && x !== '');
  return (
    <>
      {shown.map((x, i) => (
        <span key={i} className={styles.fact}>{x}</span>
      ))}
    </>
  );
}

/** Sort control for a mobile list, standing in for the table's sortable column headers. */
export function MobileSortBar<K extends string>({ options, sortKey, sortDir, onToggleSort, summary }: {
  options: readonly { id: K; label: string }[];
  sortKey: K;
  sortDir: 'asc' | 'desc';
  /** Same as clicking a column header: a new key selects it, the current key flips the direction */
  onToggleSort: (key: K) => void;
  /** Left-hand text, e.g. "12 clients" */
  summary?: ReactNode;
}) {
  return (
    <div className={styles.sortBar}>
      {summary != null && <span className={styles.sortSummary}>{summary}</span>}
      <label className={styles.sortLabel}>
        <span>Sort</span>
        <select
          className={styles.sortSelect}
          aria-label="Sort by"
          value={sortKey}
          onChange={(e) => onToggleSort(e.target.value as K)}
        >
          {options.map((o) => <option key={o.id} value={o.id}>{o.label}</option>)}
        </select>
      </label>
      <button
        type="button"
        className={styles.sortDir}
        onClick={() => onToggleSort(sortKey)}
        aria-label={sortDir === 'asc' ? 'Ascending, switch to descending' : 'Descending, switch to ascending'}
        title={sortDir === 'asc' ? 'Ascending' : 'Descending'}
      >
        <MdiIcon path={sortDir === 'asc' ? mdiSortAscending : mdiSortDescending} size={18} />
      </button>
    </div>
  );
}

/**
 * Filters that stay inline on desktop. On mobile they collapse into a "Filters" button with a count of
 * active filters, which opens them in a bottom sheet.
 */
export function MobileFilters({ count, onReset, children, label = 'Filters' }: {
  /** Number of active filters, shown on the button */
  count: number;
  /** Clears every filter; offered in the sheet when filters are active */
  onReset?: () => void;
  children: ReactNode;
  label?: string;
}) {
  const isMobile = useIsMobile();
  const [open, setOpen] = useState(false);
  if (!isMobile) return <>{children}</>;

  return (
    <>
      <Button variant="secondary" className={styles.filtersBtn} onClick={() => setOpen(true)} aria-haspopup="dialog">
        <MdiIcon path={mdiFilterVariant} size={16} />
        <span>{label}</span>
        {count > 0 && <span className={styles.filtersCount}>{count}</span>}
      </Button>
      {open && (
        <BottomSheet
          title={label}
          onClose={() => setOpen(false)}
          footer={
            <>
              {onReset && count > 0 && <Button variant="secondary" onClick={onReset}>Reset</Button>}
              <Button onClick={() => setOpen(false)}>Done</Button>
            </>
          }
        >
          <div className={styles.filterStack}>{children}</div>
        </BottomSheet>
      )}
    </>
  );
}

/**
 * Desktop: secondary filters behind a "More filters" button, in a panel under it. The count shows how
 * many of them are active, so hidden filters are never silently in effect.
 */
export function FilterPopover({ count, children, label = 'More filters' }: { count: number; children: ReactNode; label?: string }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') setOpen(false); };
    document.addEventListener('mousedown', onDown);
    document.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('mousedown', onDown);
      document.removeEventListener('keydown', onKey);
    };
  }, [open]);

  return (
    <div className={styles.popoverWrap} ref={ref}>
      <Button variant="secondary" size="small" className={styles.filtersBtn} onClick={() => setOpen(o => !o)} aria-expanded={open}>
        <MdiIcon path={mdiFilterVariant} size={14} />
        <span>{label}</span>
        {count > 0 && <span className={styles.filtersCount}>{count}</span>}
        <MdiIcon path={mdiChevronDown} size={12} />
      </Button>
      {open && <div className={styles.popover} role="group" aria-label={label}>{children}</div>}
    </div>
  );
}
