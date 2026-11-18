import { useId } from "react";

import {
  APPEARANCE_LABEL,
  MODE_HINT,
  MODE_LABEL,
  MODE_TEXT,
  SETTINGS_TITLE,
  THEME_LABEL,
} from "../components/settings/messages";
import { AgentDefaults } from "../components/settings/AgentDefaults";
import { ThemePicker } from "../components/settings/ThemePicker";
import { useAppearance } from "../hooks/useAppearance";
import { MODES } from "../lib/appearance";
import { cx } from "../ui/cx";
import { Segmented } from "../ui/Segmented";
import styles from "./SettingsPage.module.css";

const MODE_OPTIONS = MODES.map((mode) => ({ value: mode, label: MODE_TEXT[mode] }));

/**
 * Settings (theme plan rules 21 to 24): Appearance and the Agents defaults, as the prototype's settings rows.
 * Every choice applies and is kept at once, so there is no Save button.
 */
export function SettingsPage() {
  const { appearance, resolved, setTheme, setMode } = useAppearance();
  const id = useId();
  return (
    <div>
      <header className={styles.header}>
        <h1 className={styles.title}>{SETTINGS_TITLE}</h1>
      </header>
      <div className={styles.content}>
        <section className={styles.section} aria-labelledby={`${id}-appearance`}>
          <h2 id={`${id}-appearance`} className={cx("label", styles.sectionLabel)}>
            {APPEARANCE_LABEL}
          </h2>
          <div className={styles.group}>
            <div className={styles.stackRow}>
              <span id={`${id}-theme`} className={styles.name}>
                {THEME_LABEL}
              </span>
              <ThemePicker labelledBy={`${id}-theme`} theme={appearance.theme} mode={resolved} onChange={setTheme} />
            </div>
            <div className={styles.row}>
              <div className={styles.rowText}>
                <span id={`${id}-mode`} className={styles.name}>
                  {MODE_LABEL}
                </span>
                <span id={`${id}-mode-hint`} className={styles.hint}>
                  {MODE_HINT}
                </span>
              </div>
              <Segmented
                labelledBy={`${id}-mode`}
                describedBy={`${id}-mode-hint`}
                options={MODE_OPTIONS}
                value={appearance.mode}
                onChange={setMode}
              />
            </div>
          </div>
        </section>
        <AgentDefaults />
      </div>
    </div>
  );
}
