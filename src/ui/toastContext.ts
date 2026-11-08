import { createContext, useContext } from "react";

export type ToastTone = "success" | "error" | "info";

export interface ToastInput {
  tone: ToastTone;
  message: string;
  /** Extra detail in the mono face, such as a backend error code. */
  detail?: string;
}

export interface Toasts {
  /** Shows a toast and returns its id. Errors stay until dismissed; the others leave after 6 s. */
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
