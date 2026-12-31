import { useEffect, useId, useRef, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { mdiArrowLeft, mdiClose } from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import styles from './Sheet.module.css';

/** Stops the page behind a sheet from scrolling while the sheet is open. */
function useLockPageScroll() {
  useEffect(() => {
    const main = document.querySelector('main');
    if (!main) return;
    const previous = main.style.overflowY;
    main.style.overflowY = 'hidden';
    return () => { main.style.overflowY = previous; };
  }, []);
}

/** Closes on Escape, for keyboards attached to phones and tablets. A dialog opened from the sheet closes first. */
function useEscape(onClose: () => void) {
  const onCloseRef = useRef(onClose);
  useEffect(() => { onCloseRef.current = onClose; });

  // Added once: it has to run before the listener of a dialog opened later, while that is still there
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape' && !document.querySelector('[data-modal]')) onCloseRef.current(); };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, []);
}

/**
 * A detail view that covers the whole screen on mobile, with a back arrow and a title in its own top
 * bar. Rendered into the document body, so it opens in view wherever the page was scrolled to.
 */
export function FullScreenSheet({ title, actions, onClose, children }: {
  title?: ReactNode;
  /** Extra buttons on the right of the sheet's top bar */
  actions?: ReactNode;
  onClose: () => void;
  children: ReactNode;
}) {
  useLockPageScroll();
  useEscape(onClose);
  const titleId = useId();

  return createPortal(
    <div className={styles.fullScreen} role="dialog" aria-modal="true" aria-labelledby={titleId}>
      <div className={styles.fullScreenBar}>
        <button type="button" className={styles.barBtn} onClick={onClose} aria-label="Back" title="Back">
          <MdiIcon path={mdiArrowLeft} size={20} />
        </button>
        <div className={styles.fullScreenTitle} id={titleId}>{title}</div>
        {actions && <div className={styles.barActions}>{actions}</div>}
      </div>
      <div className={styles.fullScreenBody}>{children}</div>
    </div>,
    document.body,
  );
}

/** A panel that slides up from the bottom of the screen over a dimmed page, for filters and options. */
export function BottomSheet({ title, onClose, footer, children }: {
  title: ReactNode;
  onClose: () => void;
  footer?: ReactNode;
  children: ReactNode;
}) {
  useLockPageScroll();
  useEscape(onClose);
  const titleId = useId();

  return createPortal(
    <div className={styles.bottomRoot}>
      <div className={styles.backdrop} onClick={onClose} />
      <div className={styles.bottomSheet} role="dialog" aria-modal="true" aria-labelledby={titleId}>
        <div className={styles.handle} aria-hidden="true" />
        <div className={styles.bottomHeader}>
          <span className={styles.bottomTitle} id={titleId}>{title}</span>
          <button type="button" className={styles.barBtn} onClick={onClose} aria-label="Close" title="Close">
            <MdiIcon path={mdiClose} size={20} />
          </button>
        </div>
        <div className={styles.bottomBody}>{children}</div>
        {footer && <div className={styles.bottomFooter}>{footer}</div>}
      </div>
    </div>,
    document.body,
  );
}
