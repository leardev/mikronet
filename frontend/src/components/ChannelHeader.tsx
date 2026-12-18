import { mdiChevronDown, mdiChevronRight } from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import styles from './AlertsTab.module.css';

/** The collapsible header of one alert channel's settings. */
export function ChannelHeader({ icon, title, expanded, onToggle }: { icon: string; title: string; expanded: boolean; onToggle: () => void }) {
  return (
    <button type="button" className={styles.channelHeader} aria-expanded={expanded} onClick={onToggle}>
      <span className={styles.channelTitle}><MdiIcon path={icon} size={16} /> {title}</span>
      <MdiIcon path={expanded ? mdiChevronDown : mdiChevronRight} size={16} />
    </button>
  );
}
