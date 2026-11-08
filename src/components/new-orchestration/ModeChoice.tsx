import type { Mode } from "../../lib/newOrchestrationForm";
import { FieldGroup } from "../../ui/Field";
import { cx } from "../../ui/cx";
import styles from "./ModeChoice.module.css";

interface ModeChoiceProps {
  mode: Mode;
  onChange: (mode: Mode) => void;
}

const TILES: readonly { mode: Mode; title: string; description: string }[] = [
  { mode: "leader", title: "A leader agent", description: "Plans, coordinates and reviews. You approve." },
  { mode: "manual", title: "Me", description: "I write the subtasks myself." },
];

/** "Who splits the work": two tiles, the chosen one outlined in the accent. */
export function ModeChoice({ mode, onChange }: ModeChoiceProps) {
  return (
    <FieldGroup label="Who splits the work">
      <div className={styles.tiles}>
        {TILES.map((tile) => (
          <button
            key={tile.mode}
            type="button"
            className={cx(styles.tile, tile.mode === mode && styles.selected)}
            aria-pressed={tile.mode === mode}
            onClick={() => {
              onChange(tile.mode);
            }}
          >
            <span className={styles.title}>{tile.title}</span>
            <span className={styles.description}>{tile.description}</span>
          </button>
        ))}
      </div>
    </FieldGroup>
  );
}
