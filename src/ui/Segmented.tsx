import styles from "./Segmented.module.css";
import { useRovingRadio } from "./useRovingRadio";

export interface SegmentedOption<T extends string> {
  value: T;
  label: string;
}

interface SegmentedProps<T extends string> {
  options: readonly SegmentedOption<T>[];
  value: T;
  onChange: (value: T) => void;
  /** The id of the visible label that names the group. */
  labelledBy: string;
  /** The id of a hint that describes the group. */
  describedBy?: string;
}

/**
 * A segmented control with radio semantics: one choice among a few short options, applied as the
 * user moves (DESIGN_SYSTEM.md, Segmented control). Not for navigation: view tabs use
 * `aria-pressed` or `aria-current`.
 */
export function Segmented<T extends string>({ options, value, onChange, labelledBy, describedBy }: SegmentedProps<T>) {
  const item = useRovingRadio(
    options.map((option) => option.value),
    value,
    onChange,
  );
  return (
    <div role="radiogroup" aria-labelledby={labelledBy} aria-describedby={describedBy} className={styles.segmented}>
      {options.map((option, index) => (
        <button key={option.value} type="button" className={styles.segment} {...item(option.value, index)}>
          {option.label}
        </button>
      ))}
    </div>
  );
}
