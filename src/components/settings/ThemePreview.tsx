import type { ResolvedMode, ThemeName } from "../../lib/appearance";
import { Dot } from "../../ui/Dot";
import styles from "./ThemePreview.module.css";

/**
 * A small drawing of a palette (theme plan rule 22): a sidebar strip, a card, the accent and three
 * state dots. The attributes make every token inside resolve to `theme` in `mode`
 * (DESIGN_SYSTEM.md, Themes). Decorative: the tile's name and description carry the meaning.
 */
export function ThemePreview({ theme, mode }: { theme: ThemeName; mode: ResolvedMode }) {
  return (
    <div className={styles.preview} data-theme={theme} data-mode={mode} aria-hidden="true">
      <div className={styles.sidebar}>
        <span className={styles.row} />
        <span className={styles.rowShort} />
      </div>
      <div className={styles.main}>
        <div className={styles.card}>
          <span className={styles.text} />
          <span className={styles.dots}>
            <Dot kind="running" />
            <Dot kind="succeeded" />
            <Dot kind="failed" />
          </span>
        </div>
        <span className={styles.accent} />
      </div>
    </div>
  );
}
