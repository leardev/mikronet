/* eslint-disable react-refresh/only-export-components */
import type { ReactNode } from 'react';
import { mdiChevronUp, mdiChevronDown } from '@mdi/js';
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
export function StatCard({ label, value, trend }: { label: string; value: ReactNode; trend?: { direction: 'up' | 'down' | 'neutral'; text: string } }) {
  return (
    <div className={styles.statCard}>
      <div className={styles.statValue}>{value}</div>
      <div className={styles.statLabel}>{label}</div>
      {trend && (
        <div className={`${styles.statTrend} ${styles[`trend-${trend.direction}`]}`}>
          {trend.direction === 'up' ? '↑' : trend.direction === 'down' ? '↓' : '—'} {trend.text}
        </div>
      )}
    </div>
  );
}

/* ---- Status Badge ---- */
export function StatusBadge({ status }: { status: string }) {
  const s = status.toLowerCase();
  const variant =
    s === 'online' || s === 'connected' ? 'success' :
    s === 'warning' || s === 'pending' ? 'warning' :
    s === 'error' || s === 'offline' ? 'error' :
    s === 'updating' ? 'info' : 'muted';

  return (
    <span className={`${styles.badge} ${styles[`badge-${variant}`]}`}>
      <span className={styles.badgeDot} />
      {status}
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

export function Card({ title, actions, children }: { title?: ReactNode; actions?: ReactNode; children: ReactNode }) {
  return (
    <div className={styles.card}>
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
  children,
  ...props
}: {
  variant?: 'primary' | 'secondary' | 'danger';
  size?: 'small' | 'default' | 'large';
  children: ReactNode;
} & React.ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button className={`${styles.btn} ${styles[`btn-${variant}`]} ${styles[`btn-${size}`]}`} {...props}>
      {children}
    </button>
  );
}

/* ---- Input ---- */
export function Input({ label, error, ...props }: { label?: string; error?: string } & React.InputHTMLAttributes<HTMLInputElement>) {
  return (
    <div className={styles.formGroup}>
      {label && <label className={styles.formLabel}>{label}</label>}
      <input className={`${styles.input} ${error ? styles.inputError : ''}`} {...props} />
      {error && <span className={styles.formError}>{error}</span>}
    </div>
  );
}

/* ---- Select ---- */
export function Select({ label, children, ...props }: { label?: string } & React.SelectHTMLAttributes<HTMLSelectElement>) {
  return (
    <div className={styles.formGroup}>
      {label && <label className={styles.formLabel}>{label}</label>}
      <select className={styles.input} {...props}>{children}</select>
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
  'aria-label': ariaLabel,
}: {
  value: number | '';
  onChange: (value: number | '') => void;
  min?: number;
  max?: number;
  placeholder?: string;
  className?: string;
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
    <div className={`${styles.stepperWrap} ${className ?? ''}`}>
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
export function Modal({ open, onClose, title, children, footer }: { open: boolean; onClose: () => void; title: string; children: ReactNode; footer?: ReactNode }) {
  if (!open) return null;
  return (
    <div className={styles.overlay} onClick={onClose}>
      <div className={styles.modal} onClick={(e) => e.stopPropagation()}>
        <div className={styles.modalHeader}>{title}</div>
        <div className={styles.modalBody}>{children}</div>
        {footer && <div className={styles.modalFooter}>{footer}</div>}
      </div>
    </div>
  );
}

/* ---- Skeleton Loading ---- */
export function Skeleton({ width, height = 14, style }: { width?: string | number; height?: string | number; style?: React.CSSProperties }) {
  return <div className={styles.skeleton} style={{ width, height, ...style }} />;
}

export function SkeletonRow({ cols = 5 }: { cols?: number }) {
  return (
    <tr>
      {Array.from({ length: cols }, (_, i) => (
        <td key={i} style={{ padding: '10px 16px' }}>
          <Skeleton width={i === 0 ? '60%' : `${40 + ((i * 17 + 13) % 30)}%`} />
        </td>
      ))}
    </tr>
  );
}

export function SkeletonTable({ cols = 5, rows = 6 }: { cols?: number; rows?: number }) {
  return (
    <div className={styles.skeletonTable}>
      <div className={styles.skeletonTableHeader}>
        {Array.from({ length: cols }, (_, i) => (
          <Skeleton key={i} width={`${50 + ((i * 17 + 13) % 30)}%`} height={10} />
        ))}
      </div>
      <table style={{ width: '100%', borderCollapse: 'collapse' }}>
        <tbody>
          {Array.from({ length: rows }, (_, i) => (
            <SkeletonRow key={i} cols={cols} />
          ))}
        </tbody>
      </table>
    </div>
  );
}

export function SkeletonStatRow({ count = 4 }: { count?: number }) {
  return (
    <div className={styles.skeletonStatRow}>
      {Array.from({ length: count }, (_, i) => (
        <div key={i} className={styles.skeletonStatCard}>
          <Skeleton width="40%" height={24} />
          <Skeleton width="60%" height={10} style={{ marginTop: 8 }} />
        </div>
      ))}
    </div>
  );
}

export function SkeletonChart({ height = 200 }: { height?: number }) {
  return <Skeleton width="100%" height={height} style={{ borderRadius: 8 }} />;
}
export function EmptyState({ icon, title, description }: { icon: ReactNode; title: string; description?: string }) {
  return (
    <div className={styles.emptyState}>
      <div className={styles.emptyIcon}>{icon}</div>
      <div className={styles.emptyTitle}>{title}</div>
      {description && <div className={styles.emptyDesc}>{description}</div>}
    </div>
  );
}
