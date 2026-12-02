import { useCallback, useState, type ReactNode } from 'react';
import styles from './Toast.module.css';
import { MdiIcon } from './MdiIcon';
import { mdiClose, mdiCheckCircle, mdiAlertCircle, mdiInformation, mdiAlert } from '@mdi/js';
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
    setTimeout(() => {
      setToasts(prev => prev.filter(t => t.id !== id));
    }, /* longer with an action, so there is time to decide */ action ? 10_000 : 5000);
  }, []);

  const remove = useCallback((id: number) => {
    setToasts(prev => prev.filter(t => t.id !== id));
  }, []);

  const ctx: ToastContextType = {
    toast: addToast,
    success: (msg, action) => addToast('success', msg, action),
    error: (msg) => addToast('error', msg),
    info: (msg) => addToast('info', msg),
    warning: (msg) => addToast('warning', msg),
  };

  return (
    <ToastContext.Provider value={ctx}>
      {children}
      <div className={styles.container}>
        {toasts.map(t => (
          <ToastItem key={t.id} toast={t} onClose={() => remove(t.id)} />
        ))}
      </div>
    </ToastContext.Provider>
  );
}

const ICONS: Record<ToastType, string> = {
  success: mdiCheckCircle,
  error: mdiAlertCircle,
  info: mdiInformation,
  warning: mdiAlert,
};

function ToastItem({ toast, onClose }: { toast: Toast; onClose: () => void }) {
  return (
    <div className={`${styles.toast} ${styles[`toast-${toast.type}`]}`}>
      <MdiIcon path={ICONS[toast.type]} size={18} />
      <span className={styles.message}>{toast.message}</span>
      {toast.action && (
        <button type="button" className={styles.actionBtn} onClick={() => { toast.action!.onClick(); onClose(); }}>
          {toast.action.label}
        </button>
      )}
      <button className={styles.closeBtn} onClick={onClose} aria-label="Dismiss">
        <MdiIcon path={mdiClose} size={14} />
      </button>
    </div>
  );
}
