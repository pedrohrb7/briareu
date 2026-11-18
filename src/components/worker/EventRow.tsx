import { memo } from "react";

import type { LogEntryView } from "../../bindings/LogEntryView";
import { formatClock } from "../../lib/format";
import { cx } from "../../ui/cx";
import { Button } from "../../ui/Button";
import { displayEntry, previewOf, type EntryDisplay } from "./entryDisplay";
import type { EventRowModel } from "./eventRows";
import styles from "./EventRow.module.css";
import { SHOW_FULL, SUBAGENT_TAG } from "./messages";
import { visibleText } from "../diff/diffModel";

interface EventRowProps {
  row: EventRowModel;
  /** Opens the dialog with the whole entry; it fetches it when the entry was cut. */
  onShowFull: (entry: LogEntryView) => void;
}

/** The headline, with the part the display marks (a subagent's name) in monospace. */
function Headline({ text, mark }: { text: string; mark: string | null }) {
  const at = mark === null ? -1 : text.indexOf(mark);
  if (mark === null || at < 0) {
    return <>{text}</>;
  }
  return (
    <>
      {text.slice(0, at)}
      <span className="mono">{mark}</span>
      {text.slice(at + mark.length)}
    </>
  );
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

/** How an entry is introduced: nothing for what an agent says or runs, words for what needs attention. */
function introOf(entry: LogEntryView, shown: EntryDisplay): "none" | "tool" | "label" {
  if (entry.body.source === "agent") {
    switch (entry.body.event.kind) {
      case "message":
      case "command":
        return "none";
      case "tool_call":
        // A worker's question to the leader is introduced in words, in the info color.
        return shown.tone === "info" ? "label" : "tool";
    }
  }
  return shown.tone === "default" || shown.tone === "muted" ? "none" : "label";
}

/**
 * One entry of the stream as the prototype draws the inspector's events: a time and the text in
 * quiet colors (a tool call as "read src/a.ts" in mono); only a denial, a warning or an error names
 * itself in its tone. The result of a command or tool call sits under it.
 */
export const EventRow = memo(
  function EventRow({ row, onShowFull }: EventRowProps) {
    const { entry, result } = row;
    const shown = displayEntry(entry);
    const resultShown = result === null ? null : displayEntry(result);
    const body = shown.body === null ? null : previewOf(shown.body);
    const resultBody = resultShown?.body == null ? null : previewOf(resultShown.body);
    const intro = introOf(entry, shown);
    const tool = intro === "tool";

    return (
      <div className={cx(styles.row, styles[shown.tone])} data-kind={shown.label}>
        <span className={cx(styles.time, "tabular")}>{formatClock(entry.ts)}</span>
        <div className={styles.content}>
          {row.subagent === null ? null : (
            <span className={styles.subagent}>
              <span className={styles.tag}>{SUBAGENT_TAG}</span>
              {row.subagent.name === null ? null : <span className={cx("mono", styles.subagentName)}>{visibleText(row.subagent.name)}</span>}
            </span>
          )}
          {intro === "label" ? <span className={cx(styles.label, styles[`label-${shown.tone}`])}>{shown.word}</span> : null}
          {shown.headline === null && !tool ? null : (
            <span className={cx(styles.headline, (shown.headlineMono || tool) && "mono")}>
              {tool ? `${shown.word} ${shown.headline ?? ""}`.trimEnd() : <Headline text={shown.headline ?? ""} mark={shown.mark} />}
            </span>
          )}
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
  (a, b) =>
    a.row.entry === b.row.entry &&
    a.row.result === b.row.result &&
    a.row.subagent?.name === b.row.subagent?.name &&
    (a.row.subagent === null) === (b.row.subagent === null) &&
    a.onShowFull === b.onShowFull,
);
