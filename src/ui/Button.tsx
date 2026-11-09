import type { ButtonHTMLAttributes, ReactNode, Ref } from "react";

import { cx } from "./cx";
import { Spinner } from "./Spinner";
import styles from "./Button.module.css";

export type ButtonVariant = "primary" | "secondary" | "ghost" | "danger";
export type ButtonSize = "sm" | "md" | "lg" | "xl";

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: ButtonSize;
  /** A leading icon (decorative). Replaced by a spinner while `pending`. */
  icon?: ReactNode;
  /** The action is running: the label stays, a spinner shows and clicks are ignored. */
  pending?: boolean;
  ref?: Ref<HTMLButtonElement>;
}

export function Button({
  variant = "secondary",
  size = "md",
  icon,
  pending = false,
  type = "button",
  className,
  children,
  onClick,
  ...rest
}: ButtonProps) {
  const iconOnly = children === undefined;
  const classes = cx(styles.button, styles[variant], styles[size], iconOnly && styles.iconOnly, className);
  return (
    <button
      {...rest}
      type={type}
      data-variant={variant}
      className={classes}
      aria-busy={pending ? true : undefined}
      onClick={(event) => {
        if (pending) {
          event.preventDefault();
          return;
        }
        onClick?.(event);
      }}
    >
      {pending ? <Spinner /> : icon}
      {children === undefined ? null : <span className={styles.label}>{children}</span>}
    </button>
  );
}
