import { createContext, useContext } from "react";

export type ToastTone = "success" | "error" | "info";

/** A button on the toast (Undo, Show files). The toast closes after `onAction` returns. */
export interface ToastAction {
  label: string;
  onAction: () => void;
}

export interface ToastInput {
  tone: ToastTone;
  message: string;
  /** Extra detail in the mono face, such as a backend error code. */
  detail?: string;
  /**
   * One optional action. A toast with an action stays 10 s instead of 6 (it is a decision, not a
   * notice), so it must never be the only way to do the action: callers keep it reachable elsewhere.
   */
  action?: ToastAction;
}

export interface Toasts {
  /** Shows a toast and returns its id. Errors stay until dismissed; the others leave after 6 s (10 s with an action). */
  push(toast: ToastInput): number;
  dismiss(id: number): void;
}

export const ToastContext = createContext<Toasts | null>(null);

export function useToast(): Toasts {
  const toasts = useContext(ToastContext);
  if (toasts === null) {
    throw new Error("useToast must be used inside <ToastProvider>");
  }
  return toasts;
}
