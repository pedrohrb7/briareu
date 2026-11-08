import { cx } from "./cx";
import styles from "./Spinner.module.css";

/**
 * A rotating arc for short actions. Decorative: pair it with a text label (or `aria-busy` on the
 * control that is working), as the design system asks.
 */
export function Spinner({ className }: { className?: string }) {
  return (
    <svg
      className={cx(styles.spinner, className)}
      viewBox="0 0 16 16"
      fill="none"
      aria-hidden="true"
      focusable="false"
    >
      <circle className={styles.track} cx="8" cy="8" r="6" />
      <path className={styles.arc} d="M8 2a6 6 0 0 1 6 6" />
    </svg>
  );
}
