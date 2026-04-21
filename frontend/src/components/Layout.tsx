import { Outlet, NavLink, useLocation } from 'react-router-dom';
import {
  LayoutDashboard,
  Server,
  Users,
  Activity,
  Clock,
  Globe,
  Settings,
} from 'lucide-react';
import styles from './Layout.module.css';

const NAV_ITEMS = [
  { to: '/', icon: LayoutDashboard, label: 'Dashboard' },
  { to: '/devices', icon: Server, label: 'Devices' },
  { to: '/clients', icon: Users, label: 'Clients' },
  { to: '/traffic', icon: Activity, label: 'Traffic' },
  { to: '/latency', icon: Clock, label: 'Latency' },
  { to: '/map', icon: Globe, label: 'Map' },
  { to: '/settings', icon: Settings, label: 'Settings' },
];

export function Layout() {
  const location = useLocation();
  const pageTitle =
    NAV_ITEMS.find((n) => n.to === location.pathname)?.label ?? 'Dashboard';

  return (
    <div className={styles.shell}>
      <aside className={styles.sidebar}>
        <div className={styles.logo}>
          <Server size={20} />
          <span>MikroNet</span>
        </div>
        <nav className={styles.nav}>
          <div className={styles.sectionLabel}>Network</div>
          {NAV_ITEMS.map((item) => (
            <NavLink
              key={item.to}
              to={item.to}
              end={item.to === '/'}
              className={({ isActive }) =>
                `${styles.navItem} ${isActive ? styles.navItemActive : ''}`
              }
            >
              <item.icon size={16} />
              <span>{item.label}</span>
            </NavLink>
          ))}
        </nav>
      </aside>
      <div className={styles.main}>
        <header className={styles.topbar}>
          <span className={styles.breadcrumb}>{pageTitle}</span>
        </header>
        <main className={styles.content}>
          <Outlet />
        </main>
      </div>
    </div>
  );
}
