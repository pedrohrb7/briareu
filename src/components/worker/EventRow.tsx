import { memo } from "react";

import type { LogEntryView } from "../../bindings/LogEntryView";
import { formatClock } from "../../lib/format";
import { cx } from "../../ui/cx";
import { Button } from "../../ui/Button";
import { displayEntry, previewOf, type EntryDisplay } from "./entryDisplay";
import type { EventRowModel } from "./eventRows";
import styles from "./EventRow.module.css";
import { SHOW_FULL } from "./messages";

interface EventRowProps {
  row: EventRowModel;
  /** Opens the dialog with the whole entry; it fetches it when the entry was cut. */
  onShowFull: (entry: LogEntryView) => void;
}

function Body({ text, mono }: { text: string; mono: boolean }) {
  return <pre className={cx(styles.body, mono && styles.mono)}>{text}</pre>;
}

/** Whether an entry's content is collapsed, or was cut by the core: either way it can be shown in full. */
function needsFull(shown: EntryDisplay, entry: LogEntryView): boolean {
  return entry.truncated || (shown.body !== null && previewOf(shown.body).cut);
}

function FullButton({
  shown,
  entry,
  onShowFull,
}: { shown: EntryDisplay; entry: LogEntryView } & Pick<EventRowProps, "onShowFull">) {
  return (
    <Button
      variant="ghost"
      size="sm"
      className={styles.showFull}
      aria-label={`${SHOW_FULL}: ${shown.label}`}
      onClick={() => {
        onShowFull(entry);
      }}
    >
      {SHOW_FULL}
    </Button>
  );
}

/** One entry of the stream, with the result of its command or tool call under it. */
export const EventRow = memo(
  function EventRow({ row, onShowFull }: EventRowProps) {
    const { entry, result } = row;
    const shown = displayEntry(entry);
    const resultShown = result === null ? null : displayEntry(result);
    const body = shown.body === null ? null : previewOf(shown.body);
    const resultBody = resultShown?.body == null ? null : previewOf(resultShown.body);

    return (
      <div className={cx(styles.row, styles[shown.tone])} data-kind={shown.label}>
        <span className={cx(styles.time, "tabular")}>{formatClock(entry.ts)}</span>
        <div className={styles.content}>
          <div className={styles.head}>
            <span className={cx(styles.label, styles[`label-${shown.tone}`])}>{shown.label}</span>
            {shown.headline === null ? null : (
              <span className={cx(styles.headline, shown.headlineMono && styles.mono)}>{shown.headline}</span>
            )}
          </div>
          {body === null || shown.body === null ? null : <Body text={body.text} mono={shown.bodyMono} />}
          {needsFull(shown, entry) ? <FullButton shown={shown} entry={entry} onShowFull={onShowFull} /> : null}
          {result === null || resultShown === null ? null : (
            <div className={cx(styles.result, styles[resultShown.tone])}>
              <span className={cx(styles.label, styles[`label-${resultShown.tone}`])}>{resultShown.label}</span>
              {resultBody === null || resultShown.body === null ? null : (
                <Body text={resultBody.text} mono={resultShown.bodyMono} />
              )}
              {needsFull(resultShown, result) ? (
                <FullButton shown={resultShown} entry={result} onShowFull={onShowFull} />
              ) : null}
            </div>
          )}
        </div>
      </div>
    );
  },
  (a, b) => a.row.entry === b.row.entry && a.row.result === b.row.result && a.onShowFull === b.onShowFull,
);
