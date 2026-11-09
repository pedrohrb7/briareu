import { useEffect, useRef, useState } from "react";

import { formatCommaList, formatNumber, shortModel } from "../../lib/format";
import { wouldCreateCycle } from "../../lib/validation";
import { Button } from "../../ui/Button";
import { Chip } from "../../ui/Chip";
import { cx } from "../../ui/cx";
import { FieldError } from "../../ui/Field";
import { CloseIcon, MoreIcon, PencilIcon } from "../../ui/icons";
import { LinkButton } from "../../ui/LinkButton";
import { Menu } from "../../ui/Menu";
import { TextArea } from "../../ui/TextArea";
import { TextField } from "../../ui/TextField";
import { briefSegments } from "./briefDiff";
import { toPlanInput, type DraftRow, type ErrorsByRow, type RowErrors } from "./draft";
import {
  ADD_DEPENDENCY,
  ADD_SUBTASK,
  BRIEF_PLACEHOLDER,
  briefLabel,
  CHANGE_REMOVED,
  COLUMN_ACTIONS,
  COLUMN_CHANGE,
  COLUMN_MODEL,
  COLUMN_RUNS,
  COLUMN_SUBTASK,
  DEPENDENCY_CYCLE,
  dependencyChip,
  dependencyMenuLabel,
  DONE,
  editLabel,
  modelLabel,
  MODEL_DEFAULT,
  MODEL_PLACEHOLDER,
  movedAnnouncement,
  MOVE_DOWN,
  MOVE_UP,
  moreLabel,
  PLAN_TABLE,
  REMOVE,
  removeDependencyLabel,
  removedAnnouncement,
  REPLAN_TABLE,
  runsAfter,
  RUNNING_STOP,
  RUNS_AT_ONCE,
  subtaskName,
  TITLE_PLACEHOLDER,
  titleLabel,
} from "./messages";
import styles from "./PlanTable.module.css";
import { changeOf, dependencyName, indexLabel, runsText, type Change, type RowContext } from "./planRows";
import type { PlanDraft } from "./usePlanDraft";

interface PlanTableProps {
  ctx: RowContext;
  draft: PlanDraft;
  errors: ErrorsByRow;
  /** The whole briefs are not held yet: nothing can be edited, so that no cut brief is sent back. */
  locked: boolean;
}

/**
 * The subtasks of plan.html (index, model, runs) and replan.html (ref, model, runs, change) as one
 * table. A row is read, or open for editing as in row 3 of plan.html; the accepted subtasks of a
 * replan have no buttons.
 */
export function PlanTable({ ctx, draft, errors, locked }: PlanTableProps) {
  const { mode, rows } = ctx;
  const root = useRef<HTMLDivElement>(null);
  const [announcement, setAnnouncement] = useState("");
  const wasEditing = useRef<string | null>(null);

  // Done hands focus back to the row's Edit button.
  useEffect(() => {
    const previous = wasEditing.current;
    wasEditing.current = draft.editing;
    if (previous !== null && draft.editing === null) {
      root.current?.querySelector<HTMLElement>(`[data-edit-key="${CSS.escape(previous)}"]`)?.focus();
    }
  }, [draft.editing]);

  const removed = ctx.diff?.removed ?? [];

  return (
    <>
      <div
        ref={root}
        role="table"
        aria-label={mode === "plan" ? PLAN_TABLE : REPLAN_TABLE}
        className={cx(styles.table, mode === "plan" ? styles.plan : styles.replan)}
      >
        <div role="row" className={cx(styles.row, styles.head, "label")}>
          <span role="columnheader" />
          <span role="columnheader">{COLUMN_SUBTASK}</span>
          <span role="columnheader">{COLUMN_MODEL}</span>
          <span role="columnheader">{COLUMN_RUNS}</span>
          {mode === "replan" ? <span role="columnheader">{COLUMN_CHANGE}</span> : null}
          <span role="columnheader">
            <span className="visually-hidden">{COLUMN_ACTIONS}</span>
          </span>
        </div>

        {rows.map((row, index) => {
          const change = mode === "replan" ? changeOf(row, ctx) : null;
          const common = { row, position: index, count: rows.length, change, ctx, draft, errors: errors.rows[index], locked };
          return draft.editing === row.key ? <OpenRow key={row.key} {...common} /> : <ReadRow key={row.key} {...common} announce={setAnnouncement} />;
        })}

        {removed.map((gone) => {
          const old = ctx.basis.get(gone.ref);
          const subtask = ctx.subtasks.get(gone.ref);
          return (
            <div key={`removed-${gone.ref}`} role="row" className={cx(styles.row, styles.removed, styles.quiet)} data-change="removed">
              <span role="cell" className={cx(styles.index, "mono")}>
                {gone.ref}
              </span>
              <span role="cell" className={styles.content}>
                <span className={styles.title}>{gone.title}</span>
              </span>
              <span role="cell" className="mono">
                {old?.model == null ? MODEL_DEFAULT : shortModel(old.model)}
              </span>
              <span role="cell">{removedRuns(old?.depends_on ?? [])}</span>
              <span role="cell" className={styles.changeCell}>
                <span className={styles.danger}>{CHANGE_REMOVED}</span>
                {subtask?.status === "active" ? <span className={styles.note}>{RUNNING_STOP}</span> : null}
              </span>
              <span role="cell" />
            </div>
          );
        })}

        <div role="row" className={cx(styles.row, styles.addRow, mode === "plan" ? styles.addPlan : styles.addReplan)}>
          <span role="cell">
            <LinkButton disabled={locked} onClick={draft.add}>
              {ADD_SUBTASK}
            </LinkButton>
          </span>
        </div>
      </div>
      <p className="visually-hidden" role="status">
        {announcement}
      </p>
    </>
  );
}

function removedRuns(refs: readonly string[]): string {
  return refs.length === 0 ? RUNS_AT_ONCE : runsAfter(formatCommaList(refs));
}

interface RowProps {
  row: DraftRow;
  /** Zero-based place in the table. */
  position: number;
  count: number;
  change: Change | null;
  ctx: RowContext;
  draft: PlanDraft;
  errors: RowErrors | undefined;
  locked: boolean;
}

/** The color of the words of the Change column. */
function toneOf(change: Change): string | undefined {
  switch (change.kind) {
    case "accepted":
    case "added":
      return styles.success;
    case "changed":
      return styles.warning;
    case "unchanged":
      return undefined;
  }
}

function ReadRow({ row, position, count, change, ctx, draft, errors, locked, announce }: RowProps & { announce: (text: string) => void }) {
  const { mode } = ctx;
  const place = formatNumber(position + 1);
  const quiet = change !== null && (change.kind === "accepted" || change.kind === "unchanged");
  const readOnly = change?.kind === "accepted";
  const model = row.model.trim() === "" ? null : shortModel(row.model.trim());
  const name = row.title.trim() === "" ? subtaskName(place) : row.title.trim();

  function move(offset: -1 | 1): void {
    draft.apply({ type: "move", key: row.key, offset });
    announce(movedAnnouncement(name, formatNumber(position + 1 + offset), formatNumber(count)));
  }

  return (
    <div role="row" className={cx(styles.row, quiet && styles.quiet)} data-change={quiet ? undefined : change?.kind}>
      <span role="cell" className={cx(styles.index, "mono")}>
        {indexLabel(row, position + 1, change)}
      </span>
      <div role="cell" className={styles.content}>
        {quiet ? (
          <span className={change.kind === "unchanged" ? styles.quietTitle : undefined}>{row.title}</span>
        ) : (
          <>
            <span className={styles.title}>{row.title}</span>
            {mode === "plan" ? <span className={styles.brief}>{row.brief}</span> : <Brief row={row} change={change} />}
            {change?.note == null ? null : <span className={styles.note}>{change.note}</span>}
          </>
        )}
        <RowProblems errors={errors} />
      </div>
      <span role="cell" className={mode === "replan" ? cx("mono", !quiet && styles.quietTitle) : undefined}>
        {mode === "plan" ? <Chip font={model === null ? "sans" : "mono"}>{model ?? MODEL_DEFAULT}</Chip> : (model ?? MODEL_DEFAULT)}
      </span>
      <span role="cell" className={cx(row.dependsOn.length === 0 || quiet ? styles.runs : styles.runsAfter)}>
        {runsText(row, ctx)}
      </span>
      {change === null ? null : (
        <span role="cell" className={cx(styles.changeCell, toneOf(change))}>
          {change.words.map((word) => (
            <span key={word}>{word}</span>
          ))}
        </span>
      )}
      <span role="cell" className={styles.actions}>
        {readOnly ? null : (
          <>
            <Button
              variant="ghost"
              data-edit-key={row.key}
              aria-label={editLabel(place)}
              disabled={locked}
              icon={<PencilIcon />}
              onClick={() => {
                draft.open(row.key);
              }}
            />
            {locked ? (
              <Button variant="ghost" aria-label={moreLabel(place)} disabled icon={<MoreIcon />} />
            ) : (
              <Menu
                label={moreLabel(place)}
                icon={<MoreIcon />}
                items={[
                  {
                    id: "up",
                    label: MOVE_UP,
                    disabled: position === 0,
                    onSelect: () => {
                      move(-1);
                    },
                  },
                  {
                    id: "down",
                    label: MOVE_DOWN,
                    disabled: position === count - 1,
                    onSelect: () => {
                      move(1);
                    },
                  },
                  {
                    id: "remove",
                    label: REMOVE,
                    tone: "danger",
                    onSelect: () => {
                      draft.apply({ type: "remove", key: row.key });
                      announce(removedAnnouncement(name));
                    },
                  },
                ]}
              />
            )}
          </>
        )}
      </span>
    </div>
  );
}

/** The brief of a replan row in full; what a changed brief adds is highlighted, as replan.html draws it. */
function Brief({ row, change }: { row: DraftRow; change: Change | null }) {
  if (change?.oldBrief == null) {
    return <span className={styles.fullBrief}>{row.brief}</span>;
  }
  return (
    <span className={styles.fullBrief}>
      {briefSegments(change.oldBrief, row.brief).map((segment, index) =>
        segment.added ? (
          <mark key={index} className={styles.highlight}>
            {segment.text}
          </mark>
        ) : (
          segment.text
        ),
      )}
    </span>
  );
}

function RowProblems({ errors }: { errors: RowErrors | undefined }) {
  if (errors === undefined) {
    return null;
  }
  const all = [errors.title, errors.brief, errors.model, ...errors.dependencies, ...errors.other].filter((message) => message !== undefined);
  return all.length === 0 ? null : (
    <div className={styles.errors}>
      {all.map((message) => (
        <FieldError key={message}>{message}</FieldError>
      ))}
    </div>
  );
}

function OpenRow({ row, position, change, ctx, draft, errors, locked }: RowProps) {
  const place = formatNumber(position + 1);
  const cell = useRef<HTMLDivElement>(null);
  // A field the user has not been in and left empty is not flagged yet; Approve says why it waits.
  const [touched, setTouched] = useState<ReadonlySet<string>>(new Set());
  const touch = (field: string): void => {
    setTouched((current) => new Set(current).add(field));
  };
  const flagged = (field: "title" | "brief" | "model"): string | undefined => (touched.has(field) || row[field].trim() !== "" ? errors?.[field] : undefined);

  useEffect(() => {
    cell.current?.querySelector("input")?.focus();
  }, []);

  const edit = (field: "title" | "brief" | "model", value: string): void => {
    draft.apply({ type: "edit", key: row.key, field, value });
  };
  const input = toPlanInput(ctx.rows);
  const candidates = ctx.rows.filter((other) => other.key !== row.key && !row.dependsOn.includes(other.key));

  return (
    <div role="row" className={styles.row} data-open="true">
      <span role="cell" className={cx(styles.index, styles.openIndex, "mono")}>
        {indexLabel(row, position + 1, change)}
      </span>
      <div role="cell" ref={cell} className={styles.fields}>
        <TextField
          label={titleLabel(place)}
          labelHidden
          tone="inset"
          className={styles.titleInput}
          value={row.title}
          placeholder={TITLE_PLACEHOLDER}
          error={flagged("title")}
          disabled={locked}
          onChange={(event) => {
            edit("title", event.target.value);
          }}
          onBlur={() => {
            touch("title");
          }}
        />
        <TextArea
          label={briefLabel(place)}
          labelHidden
          tone="inset"
          rows={2}
          value={row.brief}
          placeholder={BRIEF_PLACEHOLDER}
          error={flagged("brief")}
          disabled={locked}
          onChange={(event) => {
            edit("brief", event.target.value);
          }}
          onBlur={() => {
            touch("brief");
          }}
        />
      </div>
      <div role="cell">
        <TextField
          label={modelLabel(place)}
          labelHidden
          tone="inset"
          font="mono"
          className={styles.modelInput}
          value={row.model}
          placeholder={MODEL_PLACEHOLDER}
          error={flagged("model")}
          disabled={locked}
          onChange={(event) => {
            edit("model", event.target.value);
          }}
          onBlur={() => {
            touch("model");
          }}
        />
      </div>
      <div role="cell" className={styles.dependencies}>
        {row.dependsOn.map((key) => {
          const name = dependencyName(ctx, key);
          return (
            <span key={key} className={styles.chip}>
              <span className={styles.chipText}>{dependencyChip(name)}</span>
              <button
                type="button"
                className={styles.chipRemove}
                aria-label={removeDependencyLabel(name)}
                onClick={() => {
                  draft.apply({ type: "undepend", key: row.key, on: key });
                }}
              >
                <CloseIcon />
              </button>
            </span>
          );
        })}
        {candidates.length === 0 ? null : (
          <Menu
            label={dependencyMenuLabel(place)}
            linkText={ADD_DEPENDENCY}
            items={candidates.map((candidate) => {
              const cycle = wouldCreateCycle(input, row.key, candidate.key);
              return {
                id: candidate.key,
                label: dependencyName(ctx, candidate.key),
                disabled: cycle,
                ...(cycle ? { reason: DEPENDENCY_CYCLE } : {}),
                onSelect: () => {
                  draft.apply({ type: "depend", key: row.key, on: candidate.key });
                },
              };
            })}
          />
        )}
        {errors?.dependencies.map((message) => <FieldError key={message}>{message}</FieldError>)}
        {errors?.other.map((message) => <FieldError key={message}>{message}</FieldError>)}
      </div>
      {change === null ? null : (
        <span role="cell" className={cx(styles.changeCell, toneOf(change))}>
          {change.words.map((word) => (
            <span key={word}>{word}</span>
          ))}
        </span>
      )}
      <span role="cell" className={styles.actions}>
        <Button size="sm" onClick={draft.done}>
          {DONE}
        </Button>
      </span>
    </div>
  );
}
