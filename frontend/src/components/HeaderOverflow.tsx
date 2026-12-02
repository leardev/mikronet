/* eslint-disable react-refresh/only-export-components */
import { createContext, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { useLocation } from 'react-router';
import { mdiCheck, mdiDotsVertical } from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import { useIsMobile } from '../hooks/useIsMobile';
import styles from './HeaderOverflow.module.css';

/*
 * On mobile, secondary page actions (refresh, export, view toggles) leave the page header and go into a
 * "⋯" menu in the top bar. The layout renders the menu; buttons inside a page header portal themselves
 * into it as menu items (see useOverflowMenu), so pages don't need separate mobile markup.
 */

interface OverflowTarget {
  /** Element the menu items are rendered into */
  target: HTMLElement;
  /** Closes the menu, after an item was chosen */
  close: () => void;
}

const OverflowTargetContext = createContext<OverflowTarget | null>(null);
const InHeaderContext = createContext(false);

/** Marks page-header actions that move into the top bar's menu on mobile. */
export function HeaderActions({ children }: { children: ReactNode }) {
  return <InHeaderContext.Provider value>{children}</InHeaderContext.Provider>;
}

/** Where a header action should render itself as a menu item, or null to render inline as usual. */
export function useOverflowMenu(): OverflowTarget | null {
  const isMobile = useIsMobile();
  const inHeader = useContext(InHeaderContext);
  const target = useContext(OverflowTargetContext);
  return isMobile && inHeader ? target : null;
}

/** One row of the top bar's menu. With `checked`, it shows as a toggle. */
export function OverflowMenuItem({ icon, label, onClick, checked, disabled }: {
  icon: string;
  label: string;
  onClick: () => void;
  checked?: boolean;
  disabled?: boolean;
}) {
  const ctx = useContext(OverflowTargetContext);
  return (
    <button
      type="button"
      role={checked === undefined ? 'menuitem' : 'menuitemcheckbox'}
      aria-checked={checked}
      className={styles.item}
      disabled={disabled}
      onClick={() => { onClick(); ctx?.close(); }}
    >
      <MdiIcon path={icon} size={18} className={styles.itemIcon} />
      <span className={styles.itemLabel}>{label}</span>
      {checked !== undefined && (
        <span className={`${styles.check} ${checked ? styles.checkOn : ''}`} aria-hidden="true">
          {checked && <MdiIcon path={mdiCheck} size={14} />}
        </span>
      )}
    </button>
  );
}

/** Renders a header action into the top bar's menu on mobile, or `inline` elsewhere. */
export function OverflowPortal({ menu, inline }: { menu: ReactNode; inline: ReactNode }) {
  const overflow = useOverflowMenu();
  return overflow ? createPortal(menu, overflow.target) : <>{inline}</>;
}

/**
 * The "⋯" button and its menu, for the mobile top bar. Children are the page's content, which can then
 * put items into the menu. The button hides itself while the menu has no items.
 */
export function OverflowMenuHost({ children, renderButton }: {
  children: ReactNode;
  /** Receives the button so the layout can place it in the top bar */
  renderButton: (button: ReactNode) => ReactNode;
}) {
  const [target, setTarget] = useState<HTMLElement | null>(null);
  const [open, setOpen] = useState(false);
  const wrapRef = useRef<HTMLDivElement>(null);
  const location = useLocation();
  const ctxValue = useMemo(() => (target ? { target, close: () => setOpen(false) } : null), [target]);

  // Close on navigation (state-during-render pattern)
  const [prevPath, setPrevPath] = useState(location.pathname);
  if (prevPath !== location.pathname) {
    setPrevPath(location.pathname);
    if (open) setOpen(false);
  }

  useEffect(() => {
    if (!open) return;
    const onDown = (e: PointerEvent) => {
      if (wrapRef.current && !wrapRef.current.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') setOpen(false); };
    document.addEventListener('pointerdown', onDown);
    document.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('pointerdown', onDown);
      document.removeEventListener('keydown', onKey);
    };
  }, [open]);

  const button = (
    <div className={styles.wrap} ref={wrapRef}>
      <button
        type="button"
        className={styles.trigger}
        aria-label="More actions"
        aria-haspopup="menu"
        aria-expanded={open}
        title="More actions"
        onClick={() => setOpen(o => !o)}
      >
        <MdiIcon path={mdiDotsVertical} size={20} />
      </button>
      <div ref={setTarget} role="menu" className={`${styles.menu} ${open ? styles.menuOpen : ''}`} />
    </div>
  );

  return (
    <>
      {renderButton(button)}
      <OverflowTargetContext.Provider value={ctxValue}>
        {children}
      </OverflowTargetContext.Provider>
    </>
  );
}
