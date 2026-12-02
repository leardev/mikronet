import type { ReactNode } from 'react';
import { MdiIcon } from './MdiIcon';
import { HeaderActions } from './HeaderOverflow';
import styles from './PageHeader.module.css';

/**
 * Page title with the page's controls. On mobile the title and subtitle are hidden (the top bar names the
 * page), and refresh, export and view toggles among the controls move into the top bar's "⋯" menu.
 */
export function PageHeader({ title, icon, subtitle, children }: { title: string; icon?: string; subtitle?: string; children?: ReactNode }) {
  return (
    <div className={styles.header}>
      <div className={styles.titleRow}>
        {icon && <span className={styles.titleIcon}><MdiIcon path={icon} size={18} /></span>}
        <h1 className={styles.title}>{title}</h1>
      </div>
      {subtitle && <span className={styles.subtitle}>{subtitle}</span>}
      {children && <div className={styles.controls}><HeaderActions>{children}</HeaderActions></div>}
    </div>
  );
}
