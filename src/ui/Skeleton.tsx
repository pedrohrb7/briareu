import { cx } from "./cx";
import styles from "./Skeleton.module.css";

/** A placeholder block for a loading list; the region that holds it sets `aria-busy`. */
export function Skeleton({ className }: { className?: string }) {
  return <span className={cx(styles.skeleton, className)} aria-hidden="true" />;
}
