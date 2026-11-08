import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";

import { AlertIcon, CheckIcon, CloseIcon, InfoIcon } from "./icons";
import { cx } from "./cx";
import { ToastContext, type ToastInput, type Toasts } from "./toastContext";
import styles from "./Toast.module.css";

const AUTO_DISMISS_MS = 6000;

interface ToastEntry extends ToastInput {
  id: number;
}

const ICONS = { success: CheckIcon, error: AlertIcon, info: InfoIcon } as const;

/** Holds the toasts and shows them bottom-right (DESIGN_SYSTEM.md, Toasts). */
export function ToastProvider({ children }: { children: ReactNode }) {
  const [toasts, setToasts] = useState<readonly ToastEntry[]>([]);
  const nextId = useRef(1);

  const api = useMemo<Toasts>(
    () => ({
      push(toast) {
        const id = nextId.current++;
        setToasts((current) => [...current, { ...toast, id }]);
        return id;
      },
      dismiss(id) {
        setToasts((current) => current.filter((toast) => toast.id !== id));
      },
    }),
    [],
  );

  return (
    <ToastContext value={api}>
      {children}
      <div className={styles.stack}>
        {toasts.map((toast) => (
          <ToastItem key={toast.id} toast={toast} toasts={api} />
        ))}
      </div>
    </ToastContext>
  );
}

function ToastItem({ toast, toasts }: { toast: ToastEntry; toasts: Toasts }) {
  const [paused, setPaused] = useState(false);
  const Icon = ICONS[toast.tone];
  const persistent = toast.tone === "error";
  const { id } = toast;

  useEffect(() => {
    if (persistent || paused) {
      return;
    }
    const timer = setTimeout(() => {
      toasts.dismiss(id);
    }, AUTO_DISMISS_MS);
    return () => {
      clearTimeout(timer);
    };
  }, [persistent, paused, toasts, id]);

  return (
    <div
      className={cx(styles.toast, styles[toast.tone])}
      role={toast.tone === "error" ? "alert" : "status"}
      onMouseEnter={() => {
        setPaused(true);
      }}
      onMouseLeave={() => {
        setPaused(false);
      }}
      onFocus={() => {
        setPaused(true);
      }}
      onBlur={() => {
        setPaused(false);
      }}
    >
      <span className={styles.icon}>
        <Icon />
      </span>
      <div className={styles.content}>
        <p className={styles.message}>{toast.message}</p>
        {toast.detail === undefined ? null : <p className={styles.detail}>{toast.detail}</p>}
      </div>
      <button type="button" className={styles.dismiss} aria-label="Dismiss notification"
        onClick={() => {
          toasts.dismiss(id);
        }}
      >
        <CloseIcon />
      </button>
    </div>
  );
}
