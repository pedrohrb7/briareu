import { useMemo, useState } from "react";

import type { LogEntryView } from "../../bindings/LogEntryView";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import type { WorkerView } from "../../bindings/WorkerView";
import { useNow } from "../../hooks/useNow";
import type { DetailEntry } from "../../lib/appState";
import { formatClockShort, formatSpan } from "../../lib/format";
import { Button } from "../../ui/Button";
import { cx } from "../../ui/cx";
import { Dot } from "../../ui/Dot";
import { LinkButton } from "../../ui/LinkButton";
import { Switch } from "../../ui/Switch";
import { buildActivity, matchesFilter, type ActivityFilter, type ActivityItem } from "./activityModel";
import styles from "./ActivityView.module.css";
import * as t from "./messages";

const FILTERS: readonly { id: ActivityFilter; label: string }[] = [
  { id: "all", label: t.FILTER_ALL },
  { id: "leader", label: t.FILTER_LEADER },
  { id: "plans", label: t.FILTER_PLANS },
  { id: "questions", label: t.FILTER_QUESTIONS },
  { id: "messages", label: t.FILTER_MESSAGES },
  { id: "checks", label: t.FILTER_CHECKS },
  { id: "workers", label: t.FILTER_WORKERS },
];

/** Entries rendered at first; older ones come on request, so a long run stays light. */
const PAGE = 150;

function Waiting({ since }: { since: number }) {
  const now = useNow();
  return <>{t.waiting(formatSpan(now - since))}</>;
}

interface UndoProps {
  onUndo?: (applyId: string) => void;
  /** The apply being undone now. */
  undoing?: string | null;
}

function Row({ entry, tools, onUndo, undoing = null }: { entry: ActivityItem; tools: boolean } & UndoProps) {
  const card = entry.highlight === true;
  const lines = tools ? entry.tools : [];
  return (
    <div className={cx(styles.act, card && styles.hl)}>
      <span className={cx(styles.time, "tabular")}>{formatClockShort(entry.ts)}</span>
      <span className={styles.rail}>
        <Dot kind={entry.dot} className={styles.railDot} />
      </span>
      <div className={cx(styles.body, card && styles.card)}>
        <div className={styles.head}>
          <span className={cx(styles.who, entry.whoAccent === true && styles.accent)}>{entry.who}</span>
          {entry.segments === undefined ? null : (
            <span className={styles.words}>
              {entry.segments.map((segment) =>
                segment.mono === true ? (
                  <span key={segment.text} className={cx("mono", styles.mono)}>
                    {segment.text}
                  </span>
                ) : (
                  segment.text
                ),
              )}
            </span>
          )}
          {entry.text === null ? null : <span className={styles.words}>{entry.text}</span>}
          {entry.mono === null ? null : <span className={cx("mono", styles.mono)}>{entry.mono}</span>}
          {card && entry.waitingSince !== undefined ? (
            <span className={cx(styles.state, styles.wait)}>
              <Waiting since={entry.waitingSince} />
            </span>
          ) : null}
          {entry.action === undefined || onUndo === undefined ? null : (
            <LinkButton
              className={styles.link}
              disabled={undoing !== null}
              aria-busy={undoing === entry.action.applyId ? true : undefined}
              onClick={() => {
                onUndo(entry.action?.applyId ?? "");
              }}
            >
              {entry.action.label}
            </LinkButton>
          )}
          {entry.trailing === null ? null : <span className={cx(styles.trailing, "tabular")}>{entry.trailing}</span>}
        </div>
        {entry.body === null ? null : <p className={entry.quote === true ? styles.quote : styles.text}>{entry.body}</p>}
        {card && entry.suggestion !== null && entry.suggestion !== undefined ? (
          <p className={styles.words}>{t.suggests(entry.suggestion)}</p>
        ) : null}
        {lines.length === 0 ? null : (
          <div className={styles.tools}>
            {lines.map((line, index) => (
              // Tool lines repeat (the same file read twice), so the position is part of the key.
              <span key={`${String(index)}-${line}`} className={cx("mono", styles.tool)} title={line}>
                {line}
              </span>
            ))}
          </div>
        )}
        {entry.state === null || card ? null : (
          <span className={cx(styles.state, styles[entry.state.tone])}>{entry.state.text}</span>
        )}
      </div>
    </div>
  );
}

interface ActivityViewProps {
  summary: OrchestrationSummary;
  detail?: DetailEntry;
  workers: readonly WorkerView[];
  leaderEntries: readonly LogEntryView[];
  /** The leader's log is still being paged in. */
  loading: boolean;
  error: string | null;
  onRetry: () => void;
  /** Undoes an apply (the Undo link of the latest one). */
  onUndo?: (applyId: string) => void;
  undoing?: string | null;
}

/** The leader's turns and the orchestration's decisions, newest first, as activity.html draws them. */
export function ActivityView({ summary, detail, workers, leaderEntries, loading, error, onRetry, onUndo, undoing }: ActivityViewProps) {
  const [filter, setFilter] = useState<ActivityFilter>("all");
  const [tools, setTools] = useState(true);
  const [limit, setLimit] = useState(PAGE);
  const items = useMemo(
    () => (detail === undefined ? [] : buildActivity({ summary, detail, workers, leaderEntries })),
    [summary, detail, workers, leaderEntries],
  );
  const shown = items.filter((entry) => matchesFilter(entry, filter));
  const visible = shown.slice(0, limit);

  return (
    <div className={styles.view}>
      <div className={styles.filters} role="group" aria-label={t.FILTERS_LABEL}>
        {FILTERS.map(({ id, label }) => (
          <button
            key={id}
            type="button"
            className={styles.filter}
            aria-pressed={filter === id}
            onClick={() => {
              setFilter(id);
              setLimit(PAGE);
            }}
          >
            {label}
          </button>
        ))}
        <span className={styles.grow} />
        <Switch className={styles.toolsSwitch} label={t.TOOL_CALLS} checked={tools} onChange={setTools} />
      </div>
      <section className={styles.timeline} aria-label={t.ACTIVITY_LABEL} aria-busy={loading}>
        {error === null ? null : (
          <p className={styles.problem} role="alert">
            <Dot kind="danger" />
            <span>
              {t.LOAD_ERROR} {error}
            </span>
            <Button size="sm" onClick={onRetry}>
              {t.RETRY}
            </Button>
          </p>
        )}
        {loading && items.length <= 1 ? (
          <p className={styles.quiet} role="status">
            {t.LOADING}
          </p>
        ) : null}
        {visible.map((entry) => (
          <Row key={entry.key} entry={entry} tools={tools} {...(onUndo === undefined ? {} : { onUndo })} {...(undoing === undefined ? {} : { undoing })} />
        ))}
        {shown.length > limit ? (
          <div className={styles.more}>
            <Button
              onClick={() => {
                setLimit(limit + PAGE);
              }}
            >
              {t.SHOW_OLDER}
            </Button>
          </div>
        ) : null}
        {shown.length === 0 && !loading ? <p className={styles.quiet}>{t.EMPTY}</p> : null}
      </section>
    </div>
  );
}
