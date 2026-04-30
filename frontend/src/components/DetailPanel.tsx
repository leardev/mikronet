import { mdiArrowExpand, mdiArrowCollapse, mdiClose } from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import { Card } from './ui';
import styles from './DetailPanel.module.css';
import type { ReactNode } from 'react';

interface DetailPanelProps {
  /** Card title (string or element) */
  title?: ReactNode;
  /** Whether the panel is expanded (detail takes most space) */
  expanded: boolean;
  /** Toggle expand */
  onToggleExpand: () => void;
  /** Close/dismiss */
  onClose: () => void;
  /** Panel body content */
  children: ReactNode;
}

/**
 * Shared detail side-panel wrapper used by split-layout pages.
 * Provides consistent expand (desktop only) and close buttons.
 */
export function DetailPanel({ title, expanded, onToggleExpand, onClose, children }: DetailPanelProps) {
  return (
    <Card title={title} actions={
      <div className={styles.panelActions}>
        <button
          className={styles.expandBtn}
          onClick={onToggleExpand}
          title={expanded ? 'Collapse panel' : 'Expand panel'}
        >
          <MdiIcon path={expanded ? mdiArrowCollapse : mdiArrowExpand} size={14} />
        </button>
        <button className={styles.closeBtn} onClick={onClose} title="Close">
          <MdiIcon path={mdiClose} size={16} />
        </button>
      </div>
    }>
      {children}
    </Card>
  );
}
