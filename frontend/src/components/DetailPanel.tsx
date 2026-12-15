import { mdiArrowExpand, mdiArrowCollapse, mdiClose } from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import { Card } from './ui';
import { FullScreenSheet } from './Sheet';
import { useIsMobile } from '../hooks/useIsMobile';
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
  /** Title of the full-screen sheet on mobile; defaults to `title` */
  sheetTitle?: ReactNode;
}

/**
 * Shared detail side-panel wrapper used by split-layout pages.
 * Provides consistent expand (desktop only) and close buttons. It stays in view while the list
 * scrolls, is never taller than the window, and scrolls its body under a fixed header. On mobile it
 * opens as a full-screen sheet instead, so the detail is in view wherever the list was scrolled to.
 */
export function DetailPanel({ title, sheetTitle, expanded, onToggleExpand, onClose, children }: DetailPanelProps) {
  const isMobile = useIsMobile();
  if (isMobile) {
    return <FullScreenSheet title={sheetTitle ?? title} onClose={onClose}>{children}</FullScreenSheet>;
  }
  return (
    <Card className={styles.stickyPanel} testId="detail-panel" scroll title={title} actions={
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
