/* eslint-disable react-refresh/only-export-components */
import { Outlet, useLocation } from 'react-router';
import { mdiEarth, mdiSwapHorizontal, mdiSwapVertical } from '@mdi/js';
import { useModules } from '../hooks/useModules';
import type { ModuleId } from '../api';
import { TabLinks } from './ui';
import styles from './TrafficArea.module.css';

/** The pages behind the "Traffic" menu entry. Each keeps its own address and module switch. */
export const TRAFFIC_VIEWS: { to: string; module: ModuleId; label: string; icon: string }[] = [
  { to: '/traffic', module: 'traffic', label: 'Applications', icon: mdiSwapVertical },
  { to: '/connections', module: 'connections', label: 'Connections', icon: mdiSwapHorizontal },
  { to: '/map', module: 'map', label: 'Map', icon: mdiEarth },
];

/** Puts the enabled traffic pages side by side as tabs, above the current one. */
export function TrafficArea() {
  const { pathname } = useLocation();
  const { isEnabled } = useModules();
  const views = TRAFFIC_VIEWS.filter(v => isEnabled(v.module) !== false);
  return (
    <div className={styles.area}>
      {views.length > 1 && <TabLinks aria-label="Traffic views" items={views} value={pathname} />}
      <Outlet />
    </div>
  );
}
