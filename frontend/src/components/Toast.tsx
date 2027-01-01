import { useCallback, useEffect, useMemo, useState, type ReactNode } from 'react';
import styles from './Toast.module.css';
import { MdiIcon } from './MdiIcon';
import { Button, IconButton } from './ui';
import { mdiClose, mdiCheckCircle, mdiAlertOctagon, mdiInformationOutline, mdiAlert } from '@mdi/js';
import { ToastContext, type ToastAction, type ToastContextType, type ToastType } from '../hooks/useToast';

interface Toast {
  id: number;
  type: ToastType;
  message: string;
  action?: ToastAction;
}

let nextId = 0;

export function ToastProvider({ children }: { children: ReactNode }) {
  const [toasts, setToasts] = useState<Toast[]>([]);

  const addToast = useCallback((type: ToastType, message: string, action?: ToastAction) => {
    const id = ++nextId;
    setToasts(prev => [...prev, { id, type, message, action }]);
  }, []);

  const remove = useCallback((id: number) => {
    setToasts(prev => prev.filter(t => t.id !== id));
  }, []);

  // Stable, so showing a toast doesn't re-run effects that depend on it (useLiveEvents would reconnect)
  const ctx = useMemo<ToastContextType>(() => ({
    toast: addToast,
    success: (msg, action) => addToast('success', msg, action),
    error: (msg) => addToast('error', msg),
    info: (msg) => addToast('info', msg),
    warning: (msg) => addToast('warning', msg),
  }), [addToast]);

  return (
    <ToastContext.Provider value={ctx}>
      {children}
      <div className={styles.container} aria-live="polite">
        {toasts.map(t => (
          <ToastItem key={t.id} toast={t} onRemove={remove} />
        ))}
      </div>
    </ToastContext.Provider>
  );
}

// Same icons as Notice
const ICONS: Record<ToastType, string> = {
  success: mdiCheckCircle,
  error: mdiAlertOctagon,
  info: mdiInformationOutline,
  warning: mdiAlert,
};

/** Errors, warnings and toasts with an action stay longer, so there is time to read or decide. */
function durationOf(toast: Toast): number {
  return toast.action || toast.type === 'error' || toast.type === 'warning' ? 10_000 : 5000;
}

function ToastItem({ toast, onRemove }: { toast: Toast; onRemove: (id: number) => void }) {
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);
  const paused = hovered || focused;
  const { id } = toast;
  const duration = durationOf(toast);

  // Stays while pointed at or focused, then gets its full time again
  useEffect(() => {
    if (paused) return;
    const timer = setTimeout(() => onRemove(id), duration);
    return () => clearTimeout(timer);
  }, [paused, id, duration, onRemove]);

  return (
    <div
      className={styles.toast}
      // Mouse only: a tap would "hover" until the next tap elsewhere
      onPointerEnter={(e) => { if (e.pointerType === 'mouse') setHovered(true); }}
      onPointerLeave={() => setHovered(false)}
      onFocus={() => setFocused(true)}
      onBlur={() => setFocused(false)}
    >
      <MdiIcon path={ICONS[toast.type]} size={18} className={`${styles.icon} ${styles[toast.type]}`} />
      <span className={`${styles.message} ${toast.action ? styles.withAction : ''}`}>{toast.message}</span>
      {toast.action && (
        <Button type="button" variant="secondary" size="small" onClick={() => { toast.action!.onClick(); onRemove(id); }}>
          {toast.action.label}
        </Button>
      )}
      <IconButton icon={mdiClose} label="Dismiss" onClick={() => onRemove(id)} />
    </div>
  );
}
