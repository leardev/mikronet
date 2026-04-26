import { useState, useEffect } from 'react';
import { Outlet, NavLink, useLocation } from 'react-router-dom';
import {
  LayoutDashboard,
  Server,
  Users,
  Activity,
  Globe,
  Settings,
  PanelLeftClose,
  PanelLeftOpen,
  Menu,
  X,
} from 'lucide-react';
import styles from './Layout.module.css';

const NAV_ITEMS = [
  { to: '/', icon: LayoutDashboard, label: 'Dashboard' },
  { to: '/devices', icon: Server, label: 'Devices' },
  { to: '/clients', icon: Users, label: 'Clients' },
  { to: '/traffic', icon: Activity, label: 'Traffic' },
  { to: '/map', icon: Globe, label: 'Map' },
  { to: '/settings', icon: Settings, label: 'Settings' },
];

const COLLAPSED_KEY = 'sidebar-collapsed';

function useIsMobile() {
  const [mobile, setMobile] = useState(window.innerWidth < 768);
  useEffect(() => {
    const mq = window.matchMedia('(max-width: 767px)');
    const handler = (e: MediaQueryListEvent) => setMobile(e.matches);
    mq.addEventListener('change', handler);
    return () => mq.removeEventListener('change', handler);
  }, []);
  return mobile;
}

export function Layout() {
  const location = useLocation();
  const isMobile = useIsMobile();
  const [collapsed, setCollapsed] = useState(() => localStorage.getItem(COLLAPSED_KEY) === '1');
  const [mobileOpen, setMobileOpen] = useState(false);

  const pageTitle =
    NAV_ITEMS.find((n) => n.to === location.pathname)?.label ?? 'Dashboard';

  // Close mobile menu on navigation
  useEffect(() => {
    setMobileOpen(false);
  }, [location.pathname]);

  function toggleCollapsed() {
    setCollapsed((c) => {
      localStorage.setItem(COLLAPSED_KEY, c ? '0' : '1');
      return !c;
    });
  }

  const sidebarClass = isMobile
    ? `${styles.sidebar} ${styles.sidebarMobile} ${mobileOpen ? styles.sidebarMobileOpen : ''}`
    : `${styles.sidebar} ${collapsed ? styles.sidebarCollapsed : ''}`;

  return (
    <div className={styles.shell}>
      {/* Mobile overlay */}
      {isMobile && mobileOpen && (
        <div className={styles.overlay} onClick={() => setMobileOpen(false)} />
      )}

      <aside className={sidebarClass}>
        <div className={styles.logo}>
          <Server size={20} />
          {(!collapsed || isMobile) && <span>MikroNet</span>}
        </div>
        <nav className={styles.nav}>
          {(!collapsed || isMobile) && <div className={styles.sectionLabel}>Network</div>}
          {NAV_ITEMS.map((item) => (
            <NavLink
              key={item.to}
              to={item.to}
              end={item.to === '/'}
              className={({ isActive }) =>
                `${styles.navItem} ${isActive ? styles.navItemActive : ''}`
              }
              title={collapsed && !isMobile ? item.label : undefined}
            >
              <item.icon size={16} />
              {(!collapsed || isMobile) && <span>{item.label}</span>}
            </NavLink>
          ))}
        </nav>
        {!isMobile && (
          <button className={styles.collapseBtn} onClick={toggleCollapsed} title={collapsed ? 'Expand sidebar' : 'Collapse sidebar'}>
            {collapsed ? <PanelLeftOpen size={16} /> : <PanelLeftClose size={16} />}
          </button>
        )}
      </aside>

      <div className={styles.main}>
        <header className={styles.topbar}>
          {isMobile && (
            <button className={styles.menuBtn} onClick={() => setMobileOpen((o) => !o)}>
              {mobileOpen ? <X size={20} /> : <Menu size={20} />}
            </button>
          )}
          <span className={styles.breadcrumb}>{pageTitle}</span>
        </header>
        <main className={styles.content}>
          <Outlet />
        </main>
      </div>
    </div>
  );
}
