import type { ReactNode } from 'react';
import { MdiIcon } from './MdiIcon';
import styles from './PageHeader.module.css';

export function PageHeader({ title, icon, subtitle, children }: { title: string; icon?: string; subtitle?: string; children?: ReactNode }) {
  return (
    <div className={styles.header}>
      <div className={styles.titleRow}>
        {icon && <span className={styles.titleIcon}><MdiIcon path={icon} size={18} /></span>}
        <h1 className={styles.title}>{title}</h1>
      </div>
      {subtitle && <span className={styles.subtitle}>{subtitle}</span>}
      {children && <div className={styles.controls}>{children}</div>}
    </div>
  );
}
