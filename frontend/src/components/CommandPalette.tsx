/* eslint-disable react-refresh/only-export-components */
import { useEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { useNavigate } from 'react-router';
import { useQuery } from '@tanstack/react-query';
import { mdiMagnify } from '@mdi/js';
import { api } from '../api';
import { MdiIcon } from './MdiIcon';
import { ClientIcon } from './ClientIcon';
import { DeviceTypeIcon } from './ui';
import styles from './CommandPalette.module.css';

export interface PaletteSection {
  to: string;
  icon: string;
  label: string;
}

interface Result {
  key: string;
  group: 'Pages' | 'Devices' | 'Clients';
  label: string;
  detail?: string;
  icon: ReactNode;
  to: string;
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

/**
 * Jump to a page, device or client by typing part of its name, address or vendor. Devices and clients
 * come from the same queries their pages use, so results are usually already cached.
 */
export function CommandPalette({ sections, onClose }: { sections: PaletteSection[]; onClose: () => void }) {
  const navigate = useNavigate();
  const inputRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState('');
  const [active, setActive] = useState(0);

  const { data: devices } = useQuery({ queryKey: ['devices'], queryFn: api.getDevices });
  const { data: clients } = useQuery({ queryKey: ['clients', '', ''], queryFn: () => api.getClients(undefined, undefined) });

  useEffect(() => { inputRef.current?.focus(); }, []);

  const results = useMemo<Result[]>(() => {
    const q = query.trim().toLowerCase();
    const has = (...values: (string | null | undefined)[]) => !q || values.some(v => v?.toLowerCase().includes(q));
    const pages: Result[] = sections
      .filter(s => has(s.label))
      .map(s => ({ key: `page:${s.to}`, group: 'Pages', label: s.label, icon: <MdiIcon path={s.icon} size={16} />, to: s.to }));
    if (!q) return pages;
    const deviceResults: Result[] = (devices ?? [])
      .filter(d => d.source !== 'UniFi' && has(d.name, d.host, d.model, d.macAddress))
      .slice(0, PER_GROUP)
      .map(d => ({
        key: `device:${d.id}`, group: 'Devices', label: d.name, detail: [d.host, d.model].filter(Boolean).join(' · '),
        icon: <DeviceTypeIcon deviceType={d.deviceType} size={16} />, to: `/devices/${d.id}`,
      }));
    const clientResults: Result[] = (clients ?? [])
      .filter(c => has(c.displayName, c.hostname, c.ipAddress, c.macAddress, c.macVendor))
      .slice(0, PER_GROUP)
      .map(c => ({
        key: `client:${c.id}`, group: 'Clients', label: c.displayName || c.hostname || c.macAddress,
        detail: [c.ipAddress, c.macVendor].filter(Boolean).join(' · '),
        icon: <ClientIcon client={c} size={16} />, to: `/clients?client=${c.id}`,
      }));
    return [...pages.slice(0, PER_GROUP), ...deviceResults, ...clientResults];
  }, [query, sections, devices, clients]);

  const activeIndex = Math.min(active, Math.max(0, results.length - 1));

  function go(r: Result | undefined) {
    if (!r) return;
    onClose();
    navigate(r.to);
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
            placeholder="Search pages, devices and clients by name, IP, MAC or vendor…"
            value={query}
            onChange={e => { setQuery(e.target.value); setActive(0); }}
            onKeyDown={onKeyDown}
            role="combobox"
            aria-expanded="true"
            aria-controls="palette-results"
            aria-activedescendant={results.length ? `palette-result-${activeIndex}` : undefined}
          />
          <kbd className={styles.kbd}>Esc</kbd>
        </div>
        <ul className={styles.results} id="palette-results" role="listbox" aria-label="Results">
          {results.length === 0 && <li className={styles.empty}>Nothing matches “{query}”</li>}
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
                  <span className={styles.resultLabel}>{r.label}</span>
                  {r.detail && <span className={styles.resultDetail}>{r.detail}</span>}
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
