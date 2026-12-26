import { useState, useRef, useEffect, useCallback, type TouchEvent } from 'react';
import { Outlet, Link, useLocation } from 'react-router';
import { mdiServerNetwork,
  mdiViewDashboard, mdiAccountMultiple, mdiHomeAccount, mdiSwapVertical, mdiEarth,
  mdiCog, mdiBackburger, mdiDotsHorizontal,
  mdiRefresh, mdiArrowUpCircleOutline, mdiMagnify, mdiLogin, mdiLogout, mdiAccountCircleOutline,
  mdiWeatherNight, mdiWeatherSunny,
  mdiLan, mdiDns, mdiTextBoxMultiple,
  mdiSwapHorizontal, mdiChartBoxOutline, mdiRadar, mdiShieldAlertOutline, mdiBellAlertOutline,
} from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import { BottomSheet } from './Sheet';
import { CommandPalette, PALETTE_SHORTCUT, usePaletteShortcut } from './CommandPalette';
import { useNavBadges } from '../hooks/useNavBadges';
import { OverflowMenuHost } from './HeaderOverflow';
import { LoadingAnnouncer, Notice, SkeletonPage } from './ui';
import { useQueryClient } from '@tanstack/react-query';
import { useIsMobile } from '../hooks/useIsMobile';
import { useAuth } from '../hooks/useAuth';
import { useTheme, type Theme } from '../hooks/useTheme';
import { useLiveEvents } from '../hooks/useLiveEvents';
import { useModules } from '../hooks/useModules';
import { useNewVersionAvailable } from '../hooks/useNewVersionAvailable';
import { useUpdateStatus } from '../hooks/useUpdateStatus';
import { useInstanceName } from '../hooks/useBranding';
import { AppLogo } from './AppLogo';
import { LoginScreen } from './LoginScreen';
import { TRAFFIC_VIEWS } from './TrafficArea';
import type { ModuleId } from '../api';
import styles from './Layout.module.css';
import { usePageTitleOverride } from '../hooks/usePageTitle';

// "v2.1.0 · abc1234" (or "dev · abc1234"): the version, then the commit it was built from
const VERSION_LABEL = `${__APP_VERSION__ === 'dev' ? 'dev' : `v${__APP_VERSION__}`} · ${__GIT_HASH__}`;
const VERSION_TITLE = `Version ${__APP_VERSION__} (commit ${__GIT_HASH__})`;

interface NavItem {
  to: string;
  icon: string;
  label: string;
  adminOnly: boolean;
  module?: ModuleId;
  /** Sidebar section (desktop) */
  group: NavGroup;
  /** Pages this entry stands for, when there are several */
  views?: string[];
}

type NavGroup = 'Overview' | 'Traffic' | 'Monitoring' | 'Admin';
const NAV_GROUPS: NavGroup[] = ['Overview', 'Traffic', 'Monitoring', 'Admin'];

const ALL_NAV_ITEMS: NavItem[] = [
  { to: '/', icon: mdiViewDashboard, label: 'Dashboard', adminOnly: false, group: 'Overview' },
  { to: '/devices', icon: mdiServerNetwork, label: 'Devices', adminOnly: false, group: 'Overview' },
  { to: '/clients', icon: mdiAccountMultiple, label: 'Clients', adminOnly: false, module: 'clients', group: 'Overview' },
  { to: '/presence', icon: mdiHomeAccount, label: "Who's home", adminOnly: false, module: 'clients', group: 'Overview' },
  { to: '/topology', icon: mdiLan, label: 'Topology', adminOnly: false, module: 'topology', group: 'Overview' },
  { to: '/traffic', icon: mdiSwapVertical, label: 'Traffic', adminOnly: false, module: 'traffic', group: 'Traffic' },
  { to: '/connections', icon: mdiSwapHorizontal, label: 'Connections', adminOnly: false, module: 'connections', group: 'Traffic' },
  { to: '/map', icon: mdiEarth, label: 'Map', adminOnly: false, module: 'map', group: 'Traffic' },
  { to: '/dns', icon: mdiDns, label: 'DNS', adminOnly: false, module: 'dns', group: 'Traffic' },
  { to: '/problems', icon: mdiBellAlertOutline, label: 'Problems', adminOnly: false, group: 'Monitoring' },
  { to: '/security', icon: mdiShieldAlertOutline, label: 'Security', adminOnly: false, module: 'security', group: 'Monitoring' },
  { to: '/watchdog', icon: mdiRadar, label: 'Watchdog', adminOnly: false, module: 'watchdog', group: 'Monitoring' },
  { to: '/logs', icon: mdiTextBoxMultiple, label: 'Logs', adminOnly: false, module: 'logs', group: 'Monitoring' },
  { to: '/reports', icon: mdiChartBoxOutline, label: 'Reports', adminOnly: false, module: 'reports', group: 'Admin' },
  { to: '/settings', icon: mdiCog, label: 'Settings', adminOnly: true, group: 'Admin' },
];

const COLLAPSED_KEY = 'sidebar-collapsed';

/** Sections given a tab in the mobile bottom bar, when enabled; the rest are under "More". */
const BOTTOM_TAB_PATHS = ['/', '/devices', '/clients', '/security'];
const BOTTOM_TAB_COUNT = 4;

/** Shorter labels where the bottom bar is tight */
const SHORT_LABELS: Record<string, string> = { '/': 'Home' };

function isActivePath(to: string, pathname: string): boolean {
  return to === '/' ? pathname === '/' : pathname === to || pathname.startsWith(`${to}/`);
}

function isCurrent(item: NavItem, pathname: string): boolean {
  return (item.views ?? [item.to]).some((to) => isActivePath(to, pathname));
}

/** One menu entry for the traffic pages, leading to the first enabled one. A single one keeps its own name. */
function groupTraffic(pages: NavItem[]): NavItem[] {
  const views = pages.filter((p) => TRAFFIC_VIEWS.some((v) => v.to === p.to)).map((p) => p.to);
  if (views.length < 2) return pages;
  return pages.flatMap((p) => {
    if (!views.includes(p.to)) return [p];
    return p.to === views[0] ? [{ ...p, label: 'Traffic', icon: mdiSwapVertical, views }] : [];
  });
}

const PULL_THRESHOLD = 60;

export function Layout() {
  const location = useLocation();
  const isMobile = useIsMobile();
  const queryClient = useQueryClient();
  const { role, authEnabled, authenticated, loading: authLoading, serverUnreachable, username, fullName, email, signIn, signOut, oidcEnabled, account } = useAuth();
  const hasAccount = account === 'local' || account === 'oidc';
  const { theme, toggle: toggleTheme, setTheme } = useTheme();
  const newVersionAvailable = useNewVersionAvailable();

  useLiveEvents(authenticated && !authLoading);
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
  // No polling before sign-in: the requests would only be rejected
  const authReady = !authLoading && (!authEnabled || authenticated);
  // Signed out, or signed in without a role (in neither the admin nor the viewer groups): every page
  // would only be refused, so the menu is empty and the main area asks to sign in
  const canBrowse = authReady && role !== 'none';
  const pages = canBrowse ? ALL_NAV_ITEMS.filter((item) =>
    (!item.adminOnly || isAdmin) && (!item.module || isEnabled(item.module) === true)) : [];
  const NAV_ITEMS = groupTraffic(pages);
  // A release to install on the server. Not while this page itself is outdated: the server was just
  // updated then, and "reload" next to "update" would be confusing
  const { data: updateStatus } = useUpdateStatus(canBrowse && isAdmin);
  const newRelease = canBrowse && isAdmin && !newVersionAvailable && updateStatus?.status === 'available' ? updateStatus.latestVersion : null;

  // Mobile bottom bar: the preferred sections that are enabled, topped up from the rest in menu order
  const preferredTabs = NAV_ITEMS.filter((item) => BOTTOM_TAB_PATHS.includes(item.to));
  const bottomTabs = [...preferredTabs, ...NAV_ITEMS.filter((item) => !preferredTabs.includes(item))].slice(0, BOTTOM_TAB_COUNT);
  const moreItems = NAV_ITEMS.filter((item) => !bottomTabs.includes(item));
  const moreActive = moreItems.some((item) => isCurrent(item, location.pathname));

  const [paletteOpen, setPaletteOpen] = useState(false);
  const openPalette = useCallback(() => setPaletteOpen(true), []);
  usePaletteShortcut(openPalette);

  const badges = useNavBadges(authReady, isEnabled('security') === true);

  const contentRef = useRef<HTMLElement>(null);
  const [pullDistance, setPullDistance] = useState(0);
  const [refreshing, setRefreshing] = useState(false);
  const touchStart = useRef({ x: 0, y: 0 });
  /** Set once a touch has moved far enough to tell a pull from a sideways swipe (tabs, stat strips) */
  const pullConfirmed = useRef(false);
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

  // Close the mobile "More" sheet on navigation (state-during-render pattern)
  const [prevPath, setPrevPath] = useState(location.pathname);
  if (prevPath !== location.pathname) {
    setPrevPath(location.pathname);
    if (mobileOpen) setMobileOpen(false);
  }

  // Pull-to-refresh touch handlers
  const onTouchStart = useCallback((e: TouchEvent<HTMLElement>) => {
    if (refreshing) return;
    const el = contentRef.current;
    // Sheets are portalled out of the page but their touches still bubble here through React
    if (!el || el.scrollTop > 0 || !el.contains(e.target as Node)) return;
    touchStart.current = { x: e.touches[0].clientX, y: e.touches[0].clientY };
    pullConfirmed.current = false;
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
    const dx = Math.abs(e.touches[0].clientX - touchStart.current.x);
    const dy = e.touches[0].clientY - touchStart.current.y;
    if (!pullConfirmed.current) {
      if (Math.max(dx, Math.abs(dy)) < 8) return;
      if (dx >= Math.abs(dy)) {
        pulling.current = false;
        return;
      }
      pullConfirmed.current = true;
    }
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

  const sidebarClass = `${styles.sidebar} ${collapsed ? styles.sidebarCollapsed : ''}`;

  return (
    <div className={styles.shell}>
      {/* Mobile navigates with the bottom bar and the "More" sheet instead of the sidebar */}
      {!isMobile && <aside className={sidebarClass}>
        <div className={styles.logo}>
          {collapsed ? (
            <button className={styles.logoBtn} onClick={toggleCollapsed} title="Expand sidebar">
              <AppLogo size={24} />
            </button>
          ) : (
            <>
              <AppLogo size={24} className={styles.logoMark} />
              <span className={styles.logoName} title={instanceName}>{instanceName}</span>
              <button className={styles.collapseBtn} onClick={toggleCollapsed} title="Collapse sidebar">
                <MdiIcon path={mdiBackburger} size={16} />
              </button>
            </>
          )}
        </div>
        <nav className={styles.nav}>
          {NAV_GROUPS.map((group) => {
            const items = NAV_ITEMS.filter((item) => item.group === group);
            if (items.length === 0) return null;
            return (
              <div key={group} className={styles.navGroup}>
                {collapsed ? <div className={styles.navDivider} /> : <div className={styles.sectionLabel}>{group}</div>}
                {items.map((item) => {
                  const badge = badges[item.to];
                  const current = isCurrent(item, location.pathname);
                  return (
                    <Link
                      key={item.to}
                      to={item.to}
                      aria-current={current ? 'page' : undefined}
                      className={`${styles.navItem} ${current ? styles.navItemActive : ''}`}
                      title={collapsed || badge ? `${item.label}${badge ? ` · ${badge.title}` : ''}` : undefined}
                    >
                      <MdiIcon path={item.icon} size={16} />
                      {!collapsed && <span className={styles.navLabel}>{item.label}</span>}
                      {badge && (
                        <span
                          className={`${collapsed ? styles.navBadgeDot : styles.navBadge} ${badge.tone === 'error' ? styles.navBadgeError : styles.navBadgeWarning}`}
                          // Kept out of the link's name, which stays the section name; the link's tooltip carries it
                          aria-hidden="true"
                        >
                          {!collapsed && badge.count}
                        </span>
                      )}
                    </Link>
                  );
                })}
              </div>
            );
          })}
        </nav>
        <div className={styles.themeToggle}>
          {collapsed ? (
            <button className={styles.navItem} onClick={toggleTheme} title={theme === 'dark' ? 'Switch to light mode' : 'Switch to dark mode'} aria-label={theme === 'dark' ? 'Switch to light mode' : 'Switch to dark mode'}>
              <MdiIcon path={theme === 'dark' ? mdiWeatherNight : mdiWeatherSunny} size={16} />
            </button>
          ) : (
            <ThemeSwitch theme={theme} setTheme={setTheme} />
          )}
        </div>
        <div className={styles.version} title={VERSION_TITLE}>
          {!collapsed && <span>{VERSION_LABEL}</span>}
        </div>
        {newRelease && (
          <Link
            to="/settings"
            className={styles.releaseLink}
            title={`MikroNet v${newRelease} can be installed on the server. Open Settings for details.`}
            aria-label={collapsed ? `Update available: v${newRelease}` : undefined}
          >
            <MdiIcon path={mdiArrowUpCircleOutline} size={collapsed ? 16 : 14} />
            {!collapsed && <span>Update available: v{newRelease}</span>}
          </Link>
        )}
        {authEnabled && (
          <div className={styles.authSection}>
            {authenticated ? (
              <>
                {!collapsed && (
                  <Link to="/account" className={`${styles.userInfo} ${styles.userLink}`} title="Your account" aria-label={`Your account${username ? `: ${username}` : ''}`}>
                    {gravatarUrl && (
                      <img src={gravatarUrl} alt="" className={styles.avatar} />
                    )}
                    <div className={styles.userText}>
                      {fullName && <span className={styles.fullName}>{fullName}</span>}
                      {username && fullName !== username && (
                        <span className={styles.username}>{username}</span>
                      )}
                    </div>
                  </Link>
                )}
                {collapsed && gravatarUrl && (
                  <img src={gravatarUrl} alt="" className={styles.avatarCollapsed} title={fullName ?? username ?? ''} />
                )}
                <button className={styles.authBtn} onClick={signOut} title="Sign out">
                  <MdiIcon path={mdiLogout} size={16} />
                  {!collapsed && <span>Sign Out</span>}
                </button>
              </>
            ) : oidcEnabled && (
              <button className={styles.authBtn} onClick={signIn} title="Sign in">
                <MdiIcon path={mdiLogin} size={16} />
                {!collapsed && <span>Sign In</span>}
              </button>
            )}
          </div>
        )}
      </aside>}

      <div className={styles.main}>
      <OverflowMenuHost renderButton={(overflowButton) => (
        <header className={styles.topbar}>
          {isMobile && <AppLogo size={20} className={styles.topbarLogo} />}
          {/* Desktop: the page shows its own title, so the bar holds search instead (the name stays for screen readers) */}
          <span className={isMobile ? styles.breadcrumb : 'sr-only'}>{pageTitle}</span>
          {!isMobile && (
            <button type="button" className={styles.searchTrigger} onClick={openPalette} aria-label="Open search">
              <MdiIcon path={mdiMagnify} size={16} />
              <span className={styles.searchTriggerText}>Search or investigate an IP…</span>
              <kbd className={styles.searchKbd}>{PALETTE_SHORTCUT}</kbd>
            </button>
          )}
          {__DEMO__ && (
            <span className={styles.demoBadge} title="Sample data, changes aren't saved">
              Demo<span className={isMobile ? 'sr-only' : undefined}> · sample data, changes aren't saved</span>
            </span>
          )}
          {newVersionAvailable && (
            <button
              className={styles.updateBtn}
              onClick={() => window.location.reload()}
              title="The server runs a newer version than this page. Reload the page to use it."
            >
              <MdiIcon path={mdiRefresh} size={16} />
              <span>{isMobile ? 'Reload' : 'This page is outdated — Reload'}</span>
            </button>
          )}
          {isMobile && (
            <div className={styles.topbarActions}>
              <button type="button" className={styles.topbarBtn} onClick={openPalette} aria-label="Open search" title="Search">
                <MdiIcon path={mdiMagnify} size={20} />
              </button>
              {overflowButton}
            </div>
          )}
        </header>
      )}>
        <main
          ref={contentRef}
          className={styles.content}
          onTouchStart={onTouchStart}
          onTouchMove={onTouchMove}
          onTouchEnd={onTouchEnd}
        >
          <LoadingAnnouncer />
          {pullDistance > 0 && (
            <div
              className={`${styles.pullIndicator} ${refreshing ? styles.pullRefreshing : ''}`}
              style={{ height: pullDistance }}
            >
              <MdiIcon path={mdiRefresh} size={20} className={refreshing ? styles.pullSpin : ''} />
            </div>
          )}
          {authLoading ? (
            <>
              {serverUnreachable && <Notice tone="warning" title="Can't reach the server">MikroNet keeps trying. Check that the backend is running.</Notice>}
              <SkeletonPage />
            </>
          ) : authEnabled && !authenticated ? (
            <LoginScreen instanceName={instanceName} />
          ) : !canBrowse ? (
            <div className={styles.loginPrompt}>
              <AppLogo size={56} />
              <h2>{instanceName}</h2>
              <p>{username ? `${username} has` : 'You have'} no access. Ask an administrator to add you to the viewer or admin group.</p>
              {authEnabled && (
                <button className={styles.loginBtn} onClick={signOut}>
                  <MdiIcon path={mdiLogout} size={18} />
                  <span>Sign Out</span>
                </button>
              )}
            </div>
          ) : (
            <Outlet />
          )}
        </main>
      </OverflowMenuHost>

        {isMobile && (
          <nav className={styles.bottomNav} aria-label="Sections">
            {bottomTabs.map((item) => (
              <Link
                key={item.to}
                to={item.to}
                aria-current={isCurrent(item, location.pathname) ? 'page' : undefined}
                className={`${styles.bottomTab} ${isCurrent(item, location.pathname) ? styles.bottomTabActive : ''}`}
              >
                <MdiIcon path={item.icon} size={22} />
                <span>{SHORT_LABELS[item.to] ?? item.label}</span>
              </Link>
            ))}
            {(moreItems.length > 0 || authEnabled) && (
              <button
                type="button"
                className={`${styles.bottomTab} ${moreActive || mobileOpen ? styles.bottomTabActive : ''}`}
                onClick={() => setMobileOpen(true)}
                aria-haspopup="dialog"
              >
                <MdiIcon path={mdiDotsHorizontal} size={22} />
                <span>More</span>
              </button>
            )}
          </nav>
        )}
      </div>

      {paletteOpen && (
        <CommandPalette pages={pages} isAdmin={isAdmin} onSignOut={authEnabled && authenticated ? signOut : undefined} onClose={() => setPaletteOpen(false)} />
      )}

      {isMobile && mobileOpen && (
        <BottomSheet title={instanceName} onClose={() => setMobileOpen(false)}>
          {moreItems.length > 0 && (
            <div className={styles.moreGrid}>
              {moreItems.map((item) => (
                <Link
                  key={item.to}
                  to={item.to}
                  aria-current={isCurrent(item, location.pathname) ? 'page' : undefined}
                  className={`${styles.moreItem} ${isCurrent(item, location.pathname) ? styles.moreItemActive : ''}`}
                  // Also for the page that is already open, which is no navigation
                  onClick={() => setMobileOpen(false)}
                >
                  <MdiIcon path={item.icon} size={22} />
                  <span>{item.label}</span>
                </Link>
              ))}
            </div>
          )}
          <div className={styles.moreList}>
            <div className={styles.moreRow}>
              <span className={styles.moreRowText}>Theme</span>
              <ThemeSwitch theme={theme} setTheme={setTheme} />
            </div>
            {newRelease && (
              <Link to="/settings" className={styles.moreRow} onClick={() => setMobileOpen(false)}>
                <MdiIcon path={mdiArrowUpCircleOutline} size={18} />
                <span className={styles.moreRowText}>Update available: v{newRelease}</span>
              </Link>
            )}
            {authEnabled && authenticated && hasAccount && (
              <Link to="/account" className={styles.moreRow} onClick={() => setMobileOpen(false)}>
                <MdiIcon path={mdiAccountCircleOutline} size={18} />
                <span className={styles.moreRowText}>Your account</span>
              </Link>
            )}
            {authEnabled && authenticated && (
              <button className={styles.moreRow} onClick={signOut}>
                {gravatarUrl
                  ? <img src={gravatarUrl} alt="" className={styles.moreAvatar} />
                  : <MdiIcon path={mdiLogout} size={18} />}
                <span className={styles.moreRowText}>
                  <span>Sign out</span>
                  {(fullName || username) && <span className={styles.moreRowSub}>{fullName ?? username}</span>}
                </span>
              </button>
            )}
            {authEnabled && !authenticated && oidcEnabled && (
              <button className={styles.moreRow} onClick={signIn}>
                <MdiIcon path={mdiLogin} size={18} />
                <span>Sign in</span>
              </button>
            )}
          </div>
          <div className={styles.moreVersion} title={VERSION_TITLE}>{VERSION_LABEL}</div>
        </BottomSheet>
      )}
    </div>
  );
}

/** Dark | Light, showing which one is active (rather than a button named after the other theme). */
function ThemeSwitch({ theme, setTheme }: { theme: Theme; setTheme: (t: Theme) => void }) {
  return (
    <div className={styles.themeSwitch} role="radiogroup" aria-label="Theme">
      {(['dark', 'light'] as const).map((t) => (
        <button
          key={t}
          type="button"
          role="radio"
          aria-checked={theme === t}
          className={`${styles.themeOption} ${theme === t ? styles.themeOptionActive : ''}`}
          onClick={() => setTheme(t)}
        >
          <MdiIcon path={t === 'dark' ? mdiWeatherNight : mdiWeatherSunny} size={14} />
          <span>{t === 'dark' ? 'Dark' : 'Light'}</span>
        </button>
      ))}
    </div>
  );
}
