import { useId, useLayoutEffect, useRef, useState } from "react";

import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import { formatTotalCost, formatTotalTokens, shortSha } from "../../lib/format";
import { Button } from "../../ui/Button";
import { cx } from "../../ui/cx";
import { Chip } from "../../ui/Chip";
import { Notice } from "../../ui/Notice";
import { OrchestrationStateText } from "../orchestrations/OrchestrationStateText";
import styles from "./OrchestrationHeader.module.css";
import {
  ALLOWLIST_EMPTY,
  ALLOWLIST_FIXED,
  baseCommitText,
  BYPASS_NOTICE_TEXT,
  BYPASS_NOTICE_TITLE,
  GOAL_SHOW_FULL,
  GOAL_SHOW_LESS,
  HEADER_LABELS,
  MODE_LABELS,
  REPO_MISSING_TITLE,
  repoMissingText,
} from "./messages";

/** The goal, two lines at most; a button shows the rest of a long one. */
function Goal({ id, text }: { id: string; text: string }) {
  const [expanded, setExpanded] = useState(false);
  const [clamped, setClamped] = useState(false);
  const heading = useRef<HTMLHeadingElement>(null);

  useLayoutEffect(() => {
    const element = heading.current;
    if (element === null || expanded) {
      return;
    }
    const measure = (): void => {
      setClamped(element.scrollHeight > element.clientHeight + 1);
    };
    measure();
    if (typeof ResizeObserver === "undefined") {
      return;
    }
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => {
      observer.disconnect();
    };
  }, [text, expanded]);

  return (
    <div className={styles.goalBlock}>
      <h1 id={id} ref={heading} className={cx(styles.goal, !expanded && styles.clamp)}>
        {text}
      </h1>
      {clamped || expanded ? (
        <Button
          variant="ghost"
          size="sm"
          className={styles.toggle}
          aria-expanded={expanded}
          onClick={() => {
            setExpanded(!expanded);
          }}
        >
          {expanded ? GOAL_SHOW_LESS : GOAL_SHOW_FULL}
        </Button>
      ) : null}
    </div>
  );
}

interface OrchestrationHeaderProps {
  summary: OrchestrationSummary;
  /** The id of the heading, so the page can label itself with the goal. */
  goalId: string;
}

/** Goal, base commit, state, totals with their markers, allowlist (rule 9a), bypass and missing-repository notices. */
export function OrchestrationHeader({ summary, goalId }: OrchestrationHeaderProps) {
  const commands = summary.allowed_commands;
  const allowlistId = useId();
  return (
    <header className={styles.header}>
      <div className={styles.top}>
        <div className={styles.titleBlock}>
          <div className={styles.titleRow}>
            {/* Keyed by the goal so a different goal starts collapsed. */}
            <Goal key={summary.goal} id={goalId} text={summary.goal} />
            <span className={styles.state}>
              <OrchestrationStateText summary={summary} />
              <Chip>{MODE_LABELS[summary.mode]}</Chip>
            </span>
          </div>
          <dl className={styles.meta}>
            <div className={styles.fact}>
              <dt className="visually-hidden">{HEADER_LABELS.baseCommit}</dt>
              <dd className="mono" title={summary.base_commit}>
                {baseCommitText(shortSha(summary.base_commit), summary.base_ref)}
              </dd>
            </div>
            <span className={styles.sep} aria-hidden="true">
              &middot;
            </span>
            <div className={cx(styles.fact, styles.repository)}>
              <dt className="visually-hidden">{HEADER_LABELS.repository}</dt>
              <dd className={cx("mono", styles.path)} title={summary.repo_path}>
                {summary.repo_path}
              </dd>
            </div>
          </dl>
        </div>
        <dl className={styles.tally}>
          <div className={styles.total}>
            <dd className="tabular">{formatTotalCost(summary.totals)}</dd>
            <dt>{HEADER_LABELS.cost}</dt>
          </div>
          <div className={styles.total}>
            <dd className="tabular">{formatTotalTokens(summary.totals)}</dd>
            <dt>{HEADER_LABELS.tokens}</dt>
          </div>
        </dl>
      </div>

      <section className={styles.allowlist} aria-labelledby={allowlistId} title={ALLOWLIST_FIXED}>
        <h2 id={allowlistId} className={styles.allowlistTitle}>
          {HEADER_LABELS.allowedCommands}
        </h2>
        {commands.length === 0 ? (
          <p className={styles.allowlistEmpty}>{ALLOWLIST_EMPTY}</p>
        ) : (
          <ul className={styles.commands}>
            {commands.map((command) => (
              <li key={command} className={cx("mono", styles.command)}>
                {command}
              </li>
            ))}
          </ul>
        )}
      </section>

      {summary.permission_mode === "bypass_permissions" ? (
        <Notice tone="warning" title={BYPASS_NOTICE_TITLE}>
          <p>{BYPASS_NOTICE_TEXT}</p>
        </Notice>
      ) : null}
      {summary.repo_missing ? (
        <Notice tone="danger" title={REPO_MISSING_TITLE} role="status">
          <p>{repoMissingText(summary.repo_path)}</p>
        </Notice>
      ) : null}
    </header>
  );
}
