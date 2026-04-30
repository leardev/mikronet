import { useState, useRef, useCallback, type TouchEvent } from 'react';
import { Outlet, NavLink, useLocation } from 'react-router-dom';
import {
  mdiViewDashboard, mdiAccountMultiple, mdiSwapVertical, mdiEarth,
  mdiCog, mdiServer, mdiBackburger, mdiForwardburger, mdiMenu,
  mdiClose, mdiRefresh,
} from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import { useQueryClient } from '@tanstack/react-query';
import { useIsMobile } from '../hooks/useIsMobile';
import styles from './Layout.module.css';

const NAV_ITEMS = [
  { to: '/', icon: mdiViewDashboard, label: 'Dashboard' },
  { to: '/clients', icon: mdiAccountMultiple, label: 'Clients' },
  { to: '/traffic', icon: mdiSwapVertical, label: 'Traffic' },
  { to: '/map', icon: mdiEarth, label: 'Map' },
  { to: '/settings', icon: mdiCog, label: 'Settings' },
];

const COLLAPSED_KEY = 'sidebar-collapsed';

const PULL_THRESHOLD = 60;

export function Layout() {
  const location = useLocation();
  const isMobile = useIsMobile();
  const queryClient = useQueryClient();
  const [collapsed, setCollapsed] = useState(() => localStorage.getItem(COLLAPSED_KEY) === '1');
  const [mobileOpen, setMobileOpen] = useState(false);

  const contentRef = useRef<HTMLElement>(null);
  const [pullDistance, setPullDistance] = useState(0);
  const [refreshing, setRefreshing] = useState(false);
  const touchStartY = useRef(0);
  const pulling = useRef(false);

  const pageTitle =
    NAV_ITEMS.find((n) => n.to === location.pathname)?.label ?? 'Dashboard';

  // Close mobile menu on navigation (state-during-render pattern)
  const [prevPath, setPrevPath] = useState(location.pathname);
  if (prevPath !== location.pathname) {
    setPrevPath(location.pathname);
    if (mobileOpen) setMobileOpen(false);
  }

  // Pull-to-refresh touch handlers
  const onTouchStart = useCallback((e: TouchEvent<HTMLElement>) => {
    if (refreshing) return;
    const el = contentRef.current;
    if (!el || el.scrollTop > 0) return;
    touchStartY.current = e.touches[0].clientY;
    pulling.current = true;
  }, [refreshing]);

  const onTouchMove = useCallback((e: TouchEvent<HTMLElement>) => {
    if (!pulling.current || refreshing) return;
    const el = contentRef.current;
    if (!el || el.scrollTop > 0) {
      pulling.current = false;
      setPullDistance(0);
      return;
    }
    const dy = e.touches[0].clientY - touchStartY.current;
    if (dy > 0) {
      setPullDistance(Math.min(dy * 0.5, 100));
    }
  }, [refreshing]);

  const onTouchEnd = useCallback(async () => {
    if (!pulling.current) return;
    pulling.current = false;
    if (pullDistance >= PULL_THRESHOLD && !refreshing) {
      setRefreshing(true);
      setPullDistance(PULL_THRESHOLD);
      await queryClient.invalidateQueries();
      setRefreshing(false);
    }
    setPullDistance(0);
  }, [pullDistance, refreshing, queryClient]);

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
          <MdiIcon path={mdiServer} size={20} />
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
              <MdiIcon path={item.icon} size={16} />
              {(!collapsed || isMobile) && <span>{item.label}</span>}
            </NavLink>
          ))}
        </nav>
        {!isMobile && (
          <button className={styles.collapseBtn} onClick={toggleCollapsed} title={collapsed ? 'Expand sidebar' : 'Collapse sidebar'}>
            {collapsed ? <MdiIcon path={mdiForwardburger} size={16} /> : <MdiIcon path={mdiBackburger} size={16} />}
          </button>
        )}
      </aside>

      <div className={styles.main}>
        <header className={styles.topbar}>
          {isMobile && (
            <button className={styles.menuBtn} onClick={() => setMobileOpen((o) => !o)}>
              {mobileOpen ? <MdiIcon path={mdiClose} size={20} /> : <MdiIcon path={mdiMenu} size={20} />}
            </button>
          )}
          <span className={styles.breadcrumb}>{pageTitle}</span>
        </header>
        <main
          ref={contentRef}
          className={styles.content}
          onTouchStart={onTouchStart}
          onTouchMove={onTouchMove}
          onTouchEnd={onTouchEnd}
        >
          {pullDistance > 0 && (
            <div
              className={`${styles.pullIndicator} ${refreshing ? styles.pullRefreshing : ''}`}
              style={{ height: pullDistance }}
            >
              <MdiIcon path={mdiRefresh} size={20} className={refreshing ? styles.pullSpin : ''} />
            </div>
          )}
          <Outlet />
        </main>
      </div>
    </div>
  );
}
