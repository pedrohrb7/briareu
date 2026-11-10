import { useId } from "react";

import { THEMES, type ResolvedMode, type ThemeName } from "../../lib/appearance";
import { useRovingRadio } from "../../ui/useRovingRadio";
import { THEME_TEXT } from "./messages";
import styles from "./ThemePicker.module.css";
import { ThemePreview } from "./ThemePreview";

interface ThemePickerProps {
  theme: ThemeName;
  /** The mode in effect, so each preview shows its palette as it would look right now. */
  mode: ResolvedMode;
  onChange: (theme: ThemeName) => void;
  /** The id of the visible label that names the group. */
  labelledBy: string;
}

/** The themes as selectable tiles with a preview each (theme plan rules 22 and 23). */
export function ThemePicker({ theme, mode, onChange, labelledBy }: ThemePickerProps) {
  const id = useId();
  const item = useRovingRadio(THEMES, theme, onChange);
  return (
    <div role="radiogroup" aria-labelledby={labelledBy} className={styles.tiles}>
      {THEMES.map((option, index) => {
        const text = THEME_TEXT[option];
        const nameId = `${id}-${option}-name`;
        const descriptionId = `${id}-${option}-description`;
        return (
          <button
            key={option}
            type="button"
            className={styles.tile}
            aria-labelledby={nameId}
            aria-describedby={descriptionId}
            {...item(option, index)}
          >
            <ThemePreview theme={option} mode={mode} />
            <span className={styles.copy}>
              <span id={nameId} className={styles.name}>
                {text.name}
              </span>
              <span id={descriptionId} className={styles.description}>
                {text.description}
              </span>
            </span>
          </button>
        );
      })}
    </div>
  );
}
