import { useState, useRef, useEffect, useCallback, useMemo, type TouchEvent } from 'react';
import { Outlet, NavLink, useLocation } from 'react-router';
import {
  mdiViewDashboard, mdiAccountMultiple, mdiSwapVertical, mdiEarth,
  mdiCog, mdiServer, mdiBackburger, mdiMenu,
  mdiClose, mdiRefresh, mdiLogin, mdiLogout,
  mdiWeatherNight, mdiWeatherSunny,
  mdiLan, mdiDns, mdiTextBoxMultiple,
  mdiSwapHorizontal, mdiChartBoxOutline, mdiRadar, mdiShieldAlertOutline,
} from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import { useQueryClient } from '@tanstack/react-query';
import { useIsMobile } from '../hooks/useIsMobile';
import { useAuth } from '../hooks/useAuth';
import { useTheme } from '../hooks/useTheme';
import { useSignalR } from '../hooks/useSignalR';
import styles from './Layout.module.css';

const ALL_NAV_ITEMS = [
  { to: '/', icon: mdiViewDashboard, label: 'Dashboard', adminOnly: false },
  { to: '/clients', icon: mdiAccountMultiple, label: 'Clients', adminOnly: false },
  { to: '/traffic', icon: mdiSwapVertical, label: 'Traffic', adminOnly: false },
  { to: '/connections', icon: mdiSwapHorizontal, label: 'Connections', adminOnly: false },
  { to: '/security', icon: mdiShieldAlertOutline, label: 'Security', adminOnly: false },
  { to: '/map', icon: mdiEarth, label: 'Map', adminOnly: false },
  { to: '/topology', icon: mdiLan, label: 'Topology', adminOnly: false },
  { to: '/dns', icon: mdiDns, label: 'DNS', adminOnly: false },
  { to: '/watchdog', icon: mdiRadar, label: 'Watchdog', adminOnly: false },
  { to: '/logs', icon: mdiTextBoxMultiple, label: 'Logs', adminOnly: false },
  { to: '/reports', icon: mdiChartBoxOutline, label: 'Reports', adminOnly: false },
  { to: '/settings', icon: mdiCog, label: 'Settings', adminOnly: true },
];

const COLLAPSED_KEY = 'sidebar-collapsed';

const PULL_THRESHOLD = 60;

export function Layout() {
  const location = useLocation();
  const isMobile = useIsMobile();
  const queryClient = useQueryClient();
  const { role, authEnabled, authenticated, username, fullName, email, signIn, signOut } = useAuth();
  const { theme, toggle: toggleTheme } = useTheme();

  // Real-time updates via SignalR
  useSignalR();
  const [collapsed, setCollapsed] = useState(() => localStorage.getItem(COLLAPSED_KEY) === '1');
  const [mobileOpen, setMobileOpen] = useState(false);
  const [gravatarUrl, setGravatarUrl] = useState<string | null>(null);

  useEffect(() => {
    if (!email) { setGravatarUrl(null); return; }
    const trimmed = email.trim().toLowerCase();
    crypto.subtle.digest('SHA-256', new TextEncoder().encode(trimmed)).then(buf => {
      const hex = Array.from(new Uint8Array(buf)).map(b => b.toString(16).padStart(2, '0')).join('');
      setGravatarUrl(`https://www.gravatar.com/avatar/${hex}?s=64&d=mp`);
    });
  }, [email]);

  const isAdmin = role === 'admin';
  const NAV_ITEMS = useMemo(
    () => ALL_NAV_ITEMS.filter((item) => !item.adminOnly || isAdmin),
    [isAdmin],
  );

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
          {!isMobile && collapsed ? (
            <button className={styles.logoBtn} onClick={toggleCollapsed} title="Expand sidebar">
              <MdiIcon path={mdiServer} size={20} />
            </button>
          ) : (
            <>
              <MdiIcon path={mdiServer} size={20} />
              <span>MikroNet</span>
              {!isMobile && (
                <button className={styles.collapseBtn} onClick={toggleCollapsed} title="Collapse sidebar">
                  <MdiIcon path={mdiBackburger} size={16} />
                </button>
              )}
            </>
          )}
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
        <div className={styles.themeToggle}>
          <button className={styles.navItem} onClick={toggleTheme} title={theme === 'dark' ? 'Switch to light mode' : 'Switch to dark mode'}>
            <MdiIcon path={theme === 'dark' ? mdiWeatherSunny : mdiWeatherNight} size={16} />
            {(!collapsed || isMobile) && <span>{theme === 'dark' ? 'Light Mode' : 'Dark Mode'}</span>}
          </button>
        </div>
        <div className={styles.version} title={__GIT_HASH__}>
          {(!collapsed || isMobile) && <span>{__GIT_HASH__}</span>}
        </div>
        {authEnabled && (
          <div className={styles.authSection}>
            {authenticated ? (
              <>
                {(!collapsed || isMobile) && (
                  <div className={styles.userInfo}>
                    {gravatarUrl && (
                      <img src={gravatarUrl} alt="" className={styles.avatar} />
                    )}
                    <div className={styles.userText}>
                      {fullName && <span className={styles.fullName}>{fullName}</span>}
                      {username && fullName !== username && (
                        <span className={styles.username}>{username}</span>
                      )}
                    </div>
                  </div>
                )}
                {collapsed && !isMobile && gravatarUrl && (
                  <img src={gravatarUrl} alt="" className={styles.avatarCollapsed} title={fullName ?? username ?? ''} />
                )}
                <button className={styles.authBtn} onClick={signOut} title="Sign out">
                  <MdiIcon path={mdiLogout} size={16} />
                  {(!collapsed || isMobile) && <span>Sign Out</span>}
                </button>
              </>
            ) : (
              <button className={styles.authBtn} onClick={signIn} title="Sign in">
                <MdiIcon path={mdiLogin} size={16} />
                {(!collapsed || isMobile) && <span>Sign In</span>}
              </button>
            )}
          </div>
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
          {authEnabled && !authenticated ? (
            <div className={styles.loginPrompt}>
              <MdiIcon path={mdiServer} size={48} />
              <h2>MikroNet</h2>
              <p>Sign in to access the network dashboard.</p>
              <button className={styles.loginBtn} onClick={signIn}>
                <MdiIcon path={mdiLogin} size={18} />
                <span>Sign In</span>
              </button>
            </div>
          ) : (
            <Outlet />
          )}
        </main>
      </div>
    </div>
  );
}
