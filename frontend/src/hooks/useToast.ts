import { createContext, useContext } from 'react';

export type ToastType = 'success' | 'error' | 'info' | 'warning';

/** A button in the toast, e.g. "Undo" */
export interface ToastAction {
  label: string;
  onClick: () => void;
}

export interface ToastContextType {
  toast: (type: ToastType, message: string, action?: ToastAction) => void;
  success: (message: string, action?: ToastAction) => void;
  error: (message: string) => void;
  info: (message: string) => void;
  warning: (message: string) => void;
}

/** Provided by {@link ToastProvider} in components/Toast. */
export const ToastContext = createContext<ToastContextType>({
  toast: () => {},
  success: () => {},
  error: () => {},
  info: () => {},
  warning: () => {},
});

export function useToast() {
  return useContext(ToastContext);
}
