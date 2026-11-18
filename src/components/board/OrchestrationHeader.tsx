import type { ReactNode } from "react";

import type { ApplyId } from "../../bindings/ApplyId";
import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import { formatClockShort, formatCostShort, formatNumber, formatTokensShort, shortSha } from "../../lib/format";
import { Chip } from "../../ui/Chip";
import { cx } from "../../ui/cx";
import { ActivityIcon } from "../../ui/icons";
import { Notice } from "../../ui/Notice";
import { StatusText } from "../../ui/StateText";
import { firstCommitLine } from "../activity/messages";
import { ApplyBar } from "../apply/ApplyBar";
import { costTitle } from "./costTitle";
import { configSentence } from "../orchestrations/messages";
import { orchestrationStatus } from "../orchestrations/status";
import styles from "./OrchestrationHeader.module.css";
import {
  ACTIVITY_OPEN,
  BYPASS_NOTICE_TEXT,
  BYPASS_NOTICE_TITLE,
  CONFIG_NOTICE_TITLE,
  FIRST_COMMIT_NOTE,
  HEADER_LABELS,
  MANUAL_META,
  MODE_LABELS,
  planVersionText,
  REPO_MISSING_TITLE,
  repoMissingText,
  SPENT_LABEL,
} from "./messages";

interface OrchestrationHeaderProps {
  summary: OrchestrationSummary;
  /** The id of the heading, so the page can label itself with the goal. */
  goalId: string;
  /** The approved plan version in force; leader mode. */
  planVersion?: number | null;
  /** The icon button that opens the Activity view (leader mode). */
  activity?: { current: boolean; onOpen: () => void };
  /** More buttons after the activity one (the leader orchestration's menu). */
  actions?: ReactNode;
  /** The words of the stage when the page knows better than the stage does (a replan waiting). */
  statusWords?: string;
  /** The folder line under the title: Apply to my folder, Undo last apply, Open folder. */
  apply?: {
    onApply: () => void;
    onUndo: (applyId: ApplyId) => void;
    undoing: boolean;
    onOpenFolder: () => void;
  };
}

/** "main@4f2a91c", or the bare hash when the base was a detached HEAD. */
function baseText(summary: OrchestrationSummary): string {
  const sha = shortSha(summary.base_commit);
  return summary.base_ref === null ? sha : `${summary.base_ref}@${sha}`;
}

/**
 * The title, the state, the quiet monospace line and the small totals, as running.html draws them,
 * and the two callouts the prototype leaves out but the product needs: bypass permissions (rule 9)
 * a repository that is gone, and the one for an orchestration whose roles load the user's configuration.
 */
export function OrchestrationHeader({ summary, goalId, planVersion = null, activity, actions, statusWords, apply }: OrchestrationHeaderProps) {
  const status = orchestrationStatus(summary);
  const manual = summary.mode === "manual";
  const totals = summary.totals;
  // Nothing spent yet: no totals at all, instead of "- spent  0 tokens".
  const spent = (totals.cost_usd !== null && totals.cost_usd > 0) || formatTokensShort(totals.usage) !== "0";
  const title = costTitle(totals);
  const configNotice = configSentence(summary.config);
  // Only when the base is that very commit: a later base commit is no longer "your first commit".
  const first = summary.first_commit !== null && summary.first_commit.commit === summary.base_commit ? summary.first_commit : null;
  const firstLine =
    first === null ? null : firstCommitLine(shortSha(first.commit), first.branch, formatClockShort(first.made_at), first.files);
  return (
    <>
      <header className={styles.top}>
        <div className={styles.titleBlock}>
          <div className={styles.titleRow}>
            <h1 id={goalId} className={styles.title} title={summary.goal}>
              {summary.goal}
            </h1>
            <StatusText dot={status.dot} tone={status.tone}>
              {statusWords ?? status.words}
            </StatusText>
            {manual ? <Chip>{MODE_LABELS.manual}</Chip> : null}
          </div>
          <p className={styles.meta}>
            <span className={styles.fact} title={summary.base_commit}>
              <span className="visually-hidden">{HEADER_LABELS.baseCommit} </span>
              {baseText(summary)}
            </span>
            {firstLine === null ? null : manual ? (
              // No Activity view in a manual orchestration: the label carries the whole line.
              <span className={styles.baseNote} title={firstLine}>
                <span aria-hidden="true">{FIRST_COMMIT_NOTE}</span>
                <span className="visually-hidden">{firstLine}</span>
              </span>
            ) : (
              <span className={styles.baseNoteQuiet}>{FIRST_COMMIT_NOTE}</span>
            )}
            {manual ? (
              MANUAL_META.map((text) => (
                <span key={text} className={styles.group}>
                  <span className={styles.sep} aria-hidden="true">
                    &middot;
                  </span>
                  <span className={styles.fact}>{text}</span>
                </span>
              ))
            ) : (
              <>
                {summary.orchestration_branch === null ? null : (
                  <>
                    <span className={styles.sep} aria-hidden="true">
                      &rarr;
                    </span>
                    <span className={cx(styles.fact, styles.branch)} title={summary.orchestration_branch}>
                      <span className="visually-hidden">{HEADER_LABELS.branch} </span>
                      {summary.orchestration_branch}
                    </span>
                  </>
                )}
                {planVersion === null ? null : (
                  <>
                    <span className={styles.sep} aria-hidden="true">
                      &middot;
                    </span>
                    <span className={styles.fact}>{planVersionText(formatNumber(planVersion))}</span>
                  </>
                )}
              </>
            )}
          </p>
        </div>
        <div className={styles.tally}>
          {spent ? (
            <dl className={styles.totals}>
              <div className={styles.total}>
                <dt>{SPENT_LABEL}</dt>
                <dd className="tabular" {...(title === undefined ? {} : { title })}>
                  {formatCostShort(totals.cost_usd)}
                </dd>
              </div>
              <div className={styles.total}>
                <dt>{HEADER_LABELS.tokens}</dt>
                <dd className="tabular">{formatTokensShort(totals.usage)}</dd>
              </div>
            </dl>
          ) : null}
          {activity === undefined ? null : (
            <button
              type="button"
              className={styles.iconButton}
              aria-label={ACTIVITY_OPEN}
              title={ACTIVITY_OPEN}
              aria-current={activity.current ? "page" : undefined}
              onClick={activity.onOpen}
            >
              <ActivityIcon />
            </button>
          )}
          {actions}
        </div>
      </header>
      {apply === undefined ? null : <ApplyBar summary={summary} {...apply} />}
      {summary.permission_mode === "bypass_permissions" || configNotice !== null || summary.repo_missing ? (
        <div className={styles.callouts}>
          {summary.permission_mode === "bypass_permissions" ? (
            <Notice tone="warning" title={BYPASS_NOTICE_TITLE}>
              <p>{BYPASS_NOTICE_TEXT}</p>
            </Notice>
          ) : null}
          {configNotice === null ? null : (
            <Notice tone="info" title={CONFIG_NOTICE_TITLE} role="status">
              <p>{configNotice}</p>
            </Notice>
          )}
          {summary.repo_missing ? (
            <Notice tone="danger" title={REPO_MISSING_TITLE} role="status">
              <p>{repoMissingText(summary.repo_path)}</p>
            </Notice>
          ) : null}
        </div>
      ) : null}
    </>
  );
}
