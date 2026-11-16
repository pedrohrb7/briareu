import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";

import { Button } from "./Button";
import { Dot, type NoteTone } from "./Dot";
import { CloseIcon } from "./icons";
import { ToastContext, type ToastInput, type Toasts } from "./toastContext";
import styles from "./Toast.module.css";

const AUTO_DISMISS_MS = 6000;
/** A toast with an action is a decision: it stays longer. */
const AUTO_DISMISS_WITH_ACTION_MS = 10_000;

interface ToastEntry extends ToastInput {
  id: number;
}

const DOTS: Record<ToastInput["tone"], NoteTone> = {
  success: "success",
  error: "danger",
  info: "info",
};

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
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);
  const paused = hovered || focused;
  const persistent = toast.tone === "error";
  const { id, action } = toast;
  const duration = action === undefined ? AUTO_DISMISS_MS : AUTO_DISMISS_WITH_ACTION_MS;

  useEffect(() => {
    if (persistent || paused) {
      return;
    }
    const timer = setTimeout(() => {
      toasts.dismiss(id);
    }, duration);
    return () => {
      clearTimeout(timer);
    };
  }, [persistent, paused, duration, toasts, id]);

  return (
    <div
      className={styles.toast}
      role={toast.tone === "error" ? "alert" : "status"}
      onMouseEnter={() => {
        setHovered(true);
      }}
      onMouseLeave={() => {
        setHovered(false);
      }}
      onFocus={() => {
        setFocused(true);
      }}
      onBlur={(event) => {
        // Moving between the buttons of the toast keeps it paused.
        if (!event.currentTarget.contains(event.relatedTarget)) {
          setFocused(false);
        }
      }}
    >
      <span className={styles.icon}>
        <Dot kind={DOTS[toast.tone]} />
      </span>
      <div className={styles.content}>
        <p className={styles.message}>{toast.message}</p>
        {toast.detail === undefined ? null : <p className={styles.detail}>{toast.detail}</p>}
      </div>
      {action === undefined ? null : (
        <Button
          size="sm"
          className={styles.action}
          onClick={() => {
            action.onAction();
            toasts.dismiss(id);
          }}
        >
          {action.label}
        </Button>
      )}
      <button
        type="button"
        className={styles.dismiss}
        aria-label="Dismiss notification"
        onClick={() => {
          toasts.dismiss(id);
        }}
      >
        <CloseIcon />
      </button>
    </div>
  );
}
