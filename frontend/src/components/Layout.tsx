import { useState, useRef, useEffect, useCallback, type TouchEvent } from 'react';
import { Outlet, NavLink, useLocation } from 'react-router';
import { mdiServerNetwork,
  mdiViewDashboard, mdiAccountMultiple, mdiSwapVertical, mdiEarth,
  mdiCog, mdiBackburger, mdiMenu,
  mdiClose, mdiRefresh, mdiLogin, mdiLogout,
  mdiWeatherNight, mdiWeatherSunny,
  mdiLan, mdiDns, mdiTextBoxMultiple,
  mdiSwapHorizontal, mdiChartBoxOutline, mdiRadar, mdiShieldAlertOutline,
} from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import { SkeletonChart } from './ui';
import { useQueryClient } from '@tanstack/react-query';
import { useIsMobile } from '../hooks/useIsMobile';
import { useAuth } from '../hooks/useAuth';
import { useTheme } from '../hooks/useTheme';
import { useSignalR } from '../hooks/useSignalR';
import { useModules } from '../hooks/useModules';
import { useNewVersionAvailable } from '../hooks/useNewVersionAvailable';
import { useInstanceName } from '../hooks/useBranding';
import { AppLogo } from './AppLogo';
import type { ModuleId } from '../api';
import styles from './Layout.module.css';
import { usePageTitleOverride } from '../hooks/usePageTitle';

// "v2.0.142 · abc1234": major.minor.build, then the commit it was built from
const VERSION_LABEL = `v${__APP_VERSION__} · ${__GIT_HASH__}`;
const VERSION_TITLE = `Version ${__APP_VERSION__} (commit ${__GIT_HASH__})`;

interface NavItem {
  to: string;
  icon: string;
  label: string;
  adminOnly: boolean;
  module?: ModuleId;
}

const ALL_NAV_ITEMS: NavItem[] = [
  { to: '/', icon: mdiViewDashboard, label: 'Dashboard', adminOnly: false },
  { to: '/devices', icon: mdiServerNetwork, label: 'Devices', adminOnly: false },
  { to: '/clients', icon: mdiAccountMultiple, label: 'Clients', adminOnly: false, module: 'clients' },
  { to: '/traffic', icon: mdiSwapVertical, label: 'Traffic', adminOnly: false, module: 'traffic' },
  { to: '/connections', icon: mdiSwapHorizontal, label: 'Connections', adminOnly: false, module: 'connections' },
  { to: '/security', icon: mdiShieldAlertOutline, label: 'Security', adminOnly: false, module: 'security' },
  { to: '/map', icon: mdiEarth, label: 'Map', adminOnly: false, module: 'map' },
  { to: '/topology', icon: mdiLan, label: 'Topology', adminOnly: false, module: 'topology' },
  { to: '/dns', icon: mdiDns, label: 'DNS', adminOnly: false, module: 'dns' },
  { to: '/watchdog', icon: mdiRadar, label: 'Watchdog', adminOnly: false, module: 'watchdog' },
  { to: '/logs', icon: mdiTextBoxMultiple, label: 'Logs', adminOnly: false, module: 'logs' },
  { to: '/reports', icon: mdiChartBoxOutline, label: 'Reports', adminOnly: false, module: 'reports' },
  { to: '/settings', icon: mdiCog, label: 'Settings', adminOnly: true },
];

const COLLAPSED_KEY = 'sidebar-collapsed';

const PULL_THRESHOLD = 60;

export function Layout() {
  const location = useLocation();
  const isMobile = useIsMobile();
  const queryClient = useQueryClient();
  const { role, authEnabled, authenticated, loading: authLoading, username, fullName, email, signIn, signOut } = useAuth();
  const { theme, toggle: toggleTheme } = useTheme();
  const newVersionAvailable = useNewVersionAvailable();

  // Real-time updates via SignalR
  useSignalR();
  const [collapsed, setCollapsed] = useState(() => localStorage.getItem(COLLAPSED_KEY) === '1');
  const [mobileOpen, setMobileOpen] = useState(false);
  // Avatar URL for the email it was computed from, so a stale one is never shown for another account
  const [gravatar, setGravatar] = useState<{ email: string; url: string } | null>(null);
  const gravatarUrl = email && gravatar?.email === email ? gravatar.url : null;

  useEffect(() => {
    if (!email) return;
    const trimmed = email.trim().toLowerCase();
    crypto.subtle.digest('SHA-256', new TextEncoder().encode(trimmed)).then(buf => {
      const hex = Array.from(new Uint8Array(buf)).map(b => b.toString(16).padStart(2, '0')).join('');
      setGravatar({ email, url: `https://www.gravatar.com/avatar/${hex}?s=64&d=mp` });
    });
  }, [email]);

  const isAdmin = role === 'admin';
  const { isEnabled } = useModules();
  const NAV_ITEMS = ALL_NAV_ITEMS.filter((item) =>
    (!item.adminOnly || isAdmin) && (!item.module || isEnabled(item.module) === true));

  const contentRef = useRef<HTMLElement>(null);
  const [pullDistance, setPullDistance] = useState(0);
  const [refreshing, setRefreshing] = useState(false);
  const touchStartY = useRef(0);
  const pulling = useRef(false);

  // Prefix match, so sub-pages like /devices/:id keep their section's title
  const pageTitle =
    ALL_NAV_ITEMS.find((n) => n.to === location.pathname)?.label
    ?? ALL_NAV_ITEMS.find((n) => n.to !== '/' && location.pathname.startsWith(`${n.to}/`))?.label
    ?? 'Dashboard';
  const instanceName = useInstanceName();

  // "Clients · Home Lab" — tells several open instances apart in the browser's tab bar
  const titleOverride = usePageTitleOverride();
  useEffect(() => {
    document.title = titleOverride ? `${titleOverride} · ${pageTitle} · ${instanceName}` : `${pageTitle} · ${instanceName}`;
  }, [pageTitle, instanceName, titleOverride]);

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
              <AppLogo size={24} />
            </button>
          ) : (
            <>
              <AppLogo size={24} className={styles.logoMark} />
              <span className={styles.logoName} title={instanceName}>{instanceName}</span>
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
        <div className={styles.version} title={VERSION_TITLE}>
          {(!collapsed || isMobile) && <span>{VERSION_LABEL}</span>}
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
          {newVersionAvailable && (
            <button
              className={styles.updateBtn}
              onClick={() => window.location.reload()}
              title="A new version has been deployed — reload to update"
            >
              <MdiIcon path={mdiRefresh} size={16} />
              <span>{isMobile ? 'Update' : 'New version available — Reload'}</span>
            </button>
          )}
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
          {authLoading ? <SkeletonChart height={320} /> : authEnabled && !authenticated ? (
            <div className={styles.loginPrompt}>
              <AppLogo size={56} />
              <h2>{instanceName}</h2>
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
