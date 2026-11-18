import styles from "./Segmented.module.css";
import { useRovingRadio } from "./useRovingRadio";

export interface SegmentedOption<T extends string> {
  value: T;
  label: string;
  /** Not selectable by click or keyboard; the arrows skip it. It still shows, so the choice is visible. */
  disabled?: boolean;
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
  // The keyboard model runs over the enabled options only, so arrows, Home and End skip a disabled one.
  const enabled = options.filter((option) => option.disabled !== true);
  const item = useRovingRadio(
    enabled.map((option) => option.value),
    value,
    onChange,
  );
  return (
    <div role="radiogroup" aria-labelledby={labelledBy} aria-describedby={describedBy} className={styles.segmented}>
      {options.map((option) =>
        option.disabled === true ? (
          <button key={option.value} type="button" role="radio" aria-checked="false" disabled className={styles.segment}>
            {option.label}
          </button>
        ) : (
          <button
            key={option.value}
            type="button"
            className={styles.segment}
            {...item(option.value, enabled.indexOf(option))}
          >
            {option.label}
          </button>
        ),
      )}
    </div>
  );
}
