/* eslint-disable react-refresh/only-export-components */
import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { useNavigate } from 'react-router';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import {
  mdiApplicationOutline, mdiBellAlertOutline, mdiClose, mdiCog, mdiDns, mdiLogout, mdiMagnify, mdiPlus, mdiRefresh, mdiShieldAlertOutline,
  mdiSwapHorizontal, mdiSwapVertical, mdiWeatherNight, mdiWeatherSunny, mdiWrenchClock,
} from '@mdi/js';
import { api, type ClientDto } from '../api';
import { useTheme } from '../hooks/useTheme';
import { SETTINGS_TABS } from '../settingsTabs';
import { formatBytes } from '../utils';
import { formatDateTime } from './device/deviceInsights';
import { getPersistedExternalOnly, getPersistedHours } from './TimeRangeSelector';
import { MdiIcon } from './MdiIcon';
import { ClientIcon } from './ClientIcon';
import { DeviceTypeIcon } from './ui';
import styles from './CommandPalette.module.css';

interface PalettePage {
  to: string;
  icon: string;
  label: string;
}

/** Other words people search a page by */
const PAGE_ALIASES: Record<string, string> = { '/traffic': 'Applications', '/problems': 'Incidents outages alerts' };

type Group = 'Pages' | 'Devices' | 'Clients' | 'Investigate' | 'Problems' | 'Applications' | 'Settings' | 'Actions' | 'Domains';

interface Result {
  key: string;
  group: Group;
  label: string;
  detail?: string;
  icon: ReactNode;
  /** A page to open, or something to do */
  go: string | (() => void);
}

const PER_GROUP = 6;

const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform);
export const PALETTE_SHORTCUT = isMac ? '⌘K' : 'Ctrl K';

/** Opens on ⌘K / Ctrl+K anywhere in the app. */
export function usePaletteShortcut(open: () => void) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        open();
      }
    };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, [open]);
}

/** The query as a complete IP address, or null. A MAC address or a part of an address is none. */
function asIp(q: string): string | null {
  if (/^\d{1,3}(\.\d{1,3}){3}$/.test(q)) return q.split('.').every(n => Number(n) <= 255) ? q : null;
  return /^[0-9a-f:.]+$/.test(q) && q.includes(':') && URL.canParse(`http://[${q}]/`) ? q : null;
}

/** Every address of a client; IPv6 addresses are stored comma-separated. */
function addressesOf(c: ClientDto): string[] {
  return [c.ipAddress, c.ipv6Address].flatMap(a => a?.split(',') ?? []).map(a => a.trim().toLowerCase()).filter(Boolean);
}

/** Every word of the query occurs somewhere in the values. */
function matches(q: string, ...values: (string | null | undefined)[]): boolean {
  const text = values.filter(Boolean).join(' ').toLowerCase();
  return q.split(/\s+/).every(word => text.includes(word));
}

/** The best matches first: the whole value, then the start of one, then the rest in their own order. */
function best<T>(items: T[], q: string, values: (item: T) => (string | null | undefined)[]): T[] {
  const rank = (item: T) => {
    const v = values(item).map(x => x?.toLowerCase());
    return v.includes(q) ? 0 : v.some(x => x?.startsWith(q)) ? 1 : 2;
  };
  return items
    .filter(i => matches(q, ...values(i)))
    .map(item => ({ item, rank: rank(item) }))
    .sort((a, b) => a.rank - b.rank)
    .slice(0, PER_GROUP)
    .map(r => r.item);
}

function useDebounced(value: string, ms: number): string {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const id = setTimeout(() => setDebounced(value), ms);
    return () => clearTimeout(id);
  }, [value, ms]);
  return debounced;
}

/**
 * Finds pages, devices, clients, problems, applications, settings and domains, runs common actions, and
 * lists where to look into an IP address or domain. Everything but the domains comes from the queries the
 * pages use, so results are usually already cached. Full screen on mobile.
 */
export function CommandPalette({ pages, isAdmin, onSignOut, onClose }: {
  /** The pages this user can open */
  pages: PalettePage[];
  isAdmin: boolean;
  onSignOut?: () => void;
  onClose: () => void;
}) {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const { theme, toggle: toggleTheme } = useTheme();
  const inputRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState('');
  const [active, setActive] = useState(0);
  const q = query.trim().toLowerCase();
  const can = (to: string) => pages.some(p => p.to === to);
  // The same range and scope the pages open with, so what is found here is also there
  const [hours] = useState(getPersistedHours);
  const [externalOnly] = useState(getPersistedExternalOnly);

  const { data: devices } = useQuery({ queryKey: ['devices'], queryFn: api.getDevices });
  const { data: clients } = useQuery({ queryKey: ['clients', '', ''], queryFn: () => api.getClients(undefined, undefined), enabled: can('/clients') });
  const { data: problems } = useQuery({ queryKey: ['problems', 'list', 'all', hours], queryFn: () => api.getProblems('all', hours) });
  const { data: traffic } = useQuery({
    queryKey: ['traffic', hours, externalOnly],
    queryFn: () => api.getTrafficApplications(hours, undefined, externalOnly),
    enabled: can('/traffic'),
  });
  const domainQuery = useDebounced(q, 250);
  const searchesDomains = can('/dns') && q.length >= 2 && asIp(q) === null;
  const { data: domains, isFetching: domainsLoading } = useQuery({
    queryKey: ['dns-top-domains', 'search', hours, domainQuery],
    queryFn: () => api.getDnsTopDomains(hours, 1, PER_GROUP, domainQuery),
    enabled: searchesDomains && domainQuery.length >= 2,
  });
  const searching = searchesDomains && (domainQuery !== q || domainsLoading);

  useEffect(() => { inputRef.current?.focus(); }, []);

  function find(): Result[] {
    const icon = (path: string) => <MdiIcon path={path} size={16} />;
    const pageResults: Result[] = (q ? best(pages, q, p => [p.label, PAGE_ALIASES[p.to] ?? null]) : pages)
      .map(p => ({ key: `page:${p.to}`, group: 'Pages', label: p.label, icon: icon(p.icon), go: p.to }));

    const commands: { label: string; keywords: string; icon: string; go: Result['go'] }[] = [
      ...(isAdmin ? [
        { label: 'Add RouterOS device', keywords: 'new router switch mikrotik', icon: mdiPlus, go: '/devices?add=1' },
        { label: 'Plan maintenance', keywords: 'silence mute alerts window', icon: mdiWrenchClock, go: '/settings?tab=alerts&maintenance=new' },
      ] : []),
      { label: theme === 'dark' ? 'Switch to light mode' : 'Switch to dark mode', keywords: 'theme', icon: theme === 'dark' ? mdiWeatherSunny : mdiWeatherNight, go: toggleTheme },
      { label: 'Refresh all data', keywords: 'reload update', icon: mdiRefresh, go: () => { void queryClient.invalidateQueries(); } },
      ...(onSignOut ? [{ label: 'Sign out', keywords: 'logout', icon: mdiLogout, go: onSignOut }] : []),
    ];
    const actions: Result[] = commands
      .filter(c => matches(q, c.label, c.keywords))
      .map(c => ({ key: `action:${c.label}`, group: 'Actions', label: c.label, icon: icon(c.icon), go: c.go }));
    if (!q) return [...pageResults, ...actions];

    const deviceResults: Result[] = best((devices ?? []).filter(d => d.source !== 'UniFi'), q, d => [d.name, d.host, d.model, d.macAddress])
      .map(d => ({
        key: `device:${d.id}`, group: 'Devices', label: d.name, detail: [d.host, d.model].filter(Boolean).join(' · '),
        icon: <DeviceTypeIcon deviceType={d.deviceType} size={16} />, go: `/devices/${d.id}`,
      }));

    const clientResults: Result[] = best(clients ?? [], q, c => [c.displayName, c.hostname, c.macAddress, c.macVendor, ...addressesOf(c)])
      .map(c => ({
        key: `client:${c.id}`, group: 'Clients', label: c.displayName || c.hostname || c.macAddress,
        detail: [c.ipAddress, c.macVendor].filter(Boolean).join(' · '),
        icon: <ClientIcon client={c} size={16} />, go: `/clients?client=${c.id}`,
      }));

    // Where to look into an address or a domain, whether or not anything here knows it
    const investigate: Result[] = [];
    const ip = asIp(q);
    if (ip || /^[^\s/:]+\.[a-z][a-z0-9-]+$/.test(q)) {
      const client = ip ? clients?.find(c => addressesOf(c).includes(ip)) : undefined;
      const add = (to: string, label: string, path: string, params: Record<string, string>) => {
        if (can(to)) investigate.push({ key: `investigate:${to}`, group: 'Investigate', label, detail: q, icon: icon(path), go: `${to}?${new URLSearchParams(params)}` });
      };
      add('/connections', 'Live connections', mdiSwapHorizontal, { ...(client ? { client: client.macAddress.toUpperCase() } : { destination: q }), hideIdle: '0' });
      add('/traffic', 'Traffic history', mdiSwapVertical, { q });
      add('/security', 'Security findings', mdiShieldAlertOutline, { q });
      if (client) add('/dns', 'DNS queries', mdiDns, { client: addressesOf(client).join(',') });
    }

    const problemResults: Result[] = best((problems?.items ?? []).flatMap(i => [i, ...i.children]), q, i => [i.title, i.detail, i.deviceName])
      .map(i => ({
        key: `problem:${i.id}`, group: 'Problems', label: i.title,
        detail: `${i.resolvedAt ? 'Resolved' : 'Open'} · ${formatDateTime(i.startedAt)}`, icon: icon(mdiBellAlertOutline),
        go: `/problems?problem=${i.id}`,
      }));

    const appResults: Result[] = best(traffic?.applications ?? [], q, a => [a.application])
      .map(a => ({
        key: `app:${a.application}`, group: 'Applications', label: a.application, detail: formatBytes(a.totalBytes),
        icon: icon(mdiApplicationOutline), go: `/traffic?${new URLSearchParams({ app: a.application })}`,
      }));

    const settings: Result[] = !isAdmin ? [] : SETTINGS_TABS
      .filter(t => matches(q, t.label, 'settings', t.keywords))
      .map(t => ({ key: `settings:${t.id}`, group: 'Settings', label: t.label, icon: icon(mdiCog), go: `/settings?tab=${t.id}` }));

    // Last: they arrive after the others and must not move what is already highlighted
    const domainResults: Result[] = !searchesDomains || domainQuery !== q ? [] : (domains?.items ?? [])
      .map(d => ({
        key: `domain:${d.domain}`, group: 'Domains', label: d.domain, detail: `${d.queryCount} ${d.queryCount === 1 ? 'query' : 'queries'}`,
        icon: icon(mdiDns), go: `/dns?${new URLSearchParams({ domain: d.domain })}`,
      }));

    return [...pageResults, ...deviceResults, ...clientResults, ...investigate, ...problemResults, ...appResults, ...settings, ...actions, ...domainResults];
  }
  const results = find();

  const activeIndex = Math.min(active, Math.max(0, results.length - 1));

  function go(r: Result | undefined) {
    if (!r) return;
    onClose();
    if (typeof r.go === 'string') navigate(r.go);
    else r.go();
  }

  function onKeyDown(e: ReactKeyboardEvent) {
    if (e.key === 'ArrowDown') { e.preventDefault(); setActive(i => Math.min(results.length - 1, i + 1)); }
    else if (e.key === 'ArrowUp') { e.preventDefault(); setActive(i => Math.max(0, i - 1)); }
    else if (e.key === 'Enter') { e.preventDefault(); go(results[activeIndex]); }
    else if (e.key === 'Escape') { e.preventDefault(); onClose(); }
  }

  // Keep the highlighted result in view while arrowing through a long list
  useEffect(() => {
    document.getElementById(`palette-result-${activeIndex}`)?.scrollIntoView({ block: 'nearest' });
  }, [activeIndex]);

  return createPortal(
    <div className={styles.root} onMouseDown={onClose}>
      <div className={styles.panel} role="dialog" aria-modal="true" aria-label="Search" onMouseDown={e => e.stopPropagation()}>
        <div className={styles.inputRow}>
          <MdiIcon path={mdiMagnify} size={18} className={styles.inputIcon} />
          <input
            ref={inputRef}
            className={styles.input}
            placeholder="Name, IP, domain, app, setting…"
            aria-label="Search"
            type="text"
            inputMode="search"
            enterKeyHint="go"
            autoComplete="off"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            value={query}
            onChange={e => { setQuery(e.target.value); setActive(0); }}
            onKeyDown={onKeyDown}
            role="combobox"
            aria-expanded="true"
            aria-controls="palette-results"
            aria-activedescendant={results.length ? `palette-result-${activeIndex}` : undefined}
          />
          <kbd className={styles.kbd}>Esc</kbd>
          <button type="button" className={styles.closeBtn} onClick={onClose} aria-label="Close search">
            <MdiIcon path={mdiClose} size={20} />
          </button>
        </div>
        {/* Scrolling by touch puts the on-screen keyboard away, which would cover the last results */}
        <ul className={styles.results} id="palette-results" role="listbox" aria-label="Results" onTouchMove={() => inputRef.current?.blur()}>
          {results.length === 0 && <li className={styles.empty}>{searching ? 'Searching…' : `Nothing matches “${query}”`}</li>}
          {results.map((r, i) => {
            const header = r.group !== results[i - 1]?.group ? r.group : null;
            return (
              <li key={r.key} role="presentation">
                {header && <div className={styles.groupLabel}>{header}</div>}
                <div
                  id={`palette-result-${i}`}
                  role="option"
                  aria-selected={i === activeIndex}
                  className={`${styles.result} ${i === activeIndex ? styles.resultActive : ''}`}
                  onMouseMove={() => setActive(i)}
                  onClick={() => go(r)}
                >
                  <span className={styles.resultIcon}>{r.icon}</span>
                  <span className={styles.resultText}>
                    <span className={styles.resultLabel}>{r.label}</span>
                    {r.detail && <span className={styles.resultDetail}>{r.detail}</span>}
                  </span>
                </div>
              </li>
            );
          })}
        </ul>
      </div>
    </div>,
    document.body,
  );
}
