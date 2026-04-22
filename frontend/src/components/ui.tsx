import type { ReactNode } from 'react';
import styles from './ui.module.css';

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
const DEVICE_TYPE_LABELS: Record<string, string> = {
  RouterOsRouter: 'RouterOS Router',
  RouterOsSwitch: 'RouterOS Switch',
  SwitchOsSwitch: 'SwitchOS Switch',
};
export function formatDeviceType(raw: string): string {
  return DEVICE_TYPE_LABELS[raw] ?? raw;
}

export function SourceBadge({ source }: { source: string }) {
  const variant = source === 'UniFi' ? 'unifi' : 'mikrotik';
  return (
    <span className={`${styles.sourceBadge} ${styles[`source-${variant}`]}`}>{source}</span>
  );
}

export function Card({ title, actions, children }: { title?: string; actions?: ReactNode; children: ReactNode }) {
  return (
    <div className={styles.card}>
      {title && (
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

/* ---- Empty State ---- */
export function EmptyState({ icon, title, description }: { icon: ReactNode; title: string; description?: string }) {
  return (
    <div className={styles.emptyState}>
      <div className={styles.emptyIcon}>{icon}</div>
      <div className={styles.emptyTitle}>{title}</div>
      {description && <div className={styles.emptyDesc}>{description}</div>}
    </div>
  );
}
