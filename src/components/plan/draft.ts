// The plan under review as rows the user can edit, and the pure rules around them: turning rows
// into the `PlanInput` the core takes, counting the edits, the changes against the approved plan
// (the same shape as the core's `PlanDiff`), and the validation errors by row. No copy here.

import type { DiffSubtask } from "../../bindings/DiffSubtask";
import type { FieldError } from "../../bindings/FieldError";
import type { PlanDiff } from "../../bindings/PlanDiff";
import type { PlanField } from "../../bindings/PlanField";
import type { PlanInput } from "../../bindings/PlanInput";
import type { PlanSubtaskView } from "../../bindings/PlanSubtaskView";
import type { PlanVersionView } from "../../bindings/PlanVersionView";

/** One subtask of the plan being reviewed. */
export interface DraftRow {
  /** The `key` of the `PlanSubtaskInput`: the subtask's ref, or a unique string for one the user added. */
  key: string;
  /** The ref the subtask has in the version under review; `null` for a row the user added. */
  ref: string | null;
  title: string;
  brief: string;
  provider: string;
  /** Blank means the CLI's default model. */
  model: string;
  /** Keys of the rows that must be accepted first. */
  dependsOn: string[];
  rerun: boolean;
}

export function rowOf(subtask: PlanSubtaskView): DraftRow {
  return {
    key: subtask.ref,
    ref: subtask.ref,
    title: subtask.title,
    brief: subtask.brief,
    provider: subtask.provider,
    model: subtask.model ?? "",
    dependsOn: [...subtask.depends_on],
    rerun: subtask.rerun,
  };
}

export function rowsOf(plan: PlanVersionView): DraftRow[] {
  return plan.subtasks.map(rowOf);
}

/** The plan as the core takes it back: the edited version of the pending proposal. */
export function toPlanInput(rows: readonly DraftRow[]): PlanInput {
  return {
    subtasks: rows.map((row) => ({
      key: row.key,
      title: row.title.trim(),
      brief: row.brief,
      provider: row.provider,
      model: row.model.trim() === "" ? null : row.model.trim(),
      depends_on: [...row.dependsOn],
      rerun: row.rerun,
    })),
  };
}

// --- Editing ----------------------------------------------------------------------------------

export type RowAction =
  | { type: "edit"; key: string; field: "title" | "brief" | "model"; value: string }
  | { type: "add"; key: string; provider: string }
  | { type: "remove"; key: string }
  | { type: "move"; key: string; offset: -1 | 1 }
  | { type: "depend"; key: string; on: string }
  | { type: "undepend"; key: string; on: string };

/** The rows after one action. A removed row also leaves the dependencies of the others. */
export function applyAction(rows: readonly DraftRow[], action: RowAction): DraftRow[] {
  switch (action.type) {
    case "edit":
      return rows.map((row) => (row.key === action.key ? { ...row, [action.field]: action.value } : row));
    case "add":
      return [
        ...rows,
        { key: action.key, ref: null, title: "", brief: "", provider: action.provider, model: "", dependsOn: [], rerun: false },
      ];
    case "remove":
      return rows
        .filter((row) => row.key !== action.key)
        .map((row) => (row.dependsOn.includes(action.key) ? { ...row, dependsOn: row.dependsOn.filter((dep) => dep !== action.key) } : row));
    case "move": {
      const from = rows.findIndex((row) => row.key === action.key);
      const to = from + action.offset;
      const moved = rows[from];
      const other = rows[to];
      if (moved === undefined || other === undefined) {
        return [...rows];
      }
      const next = [...rows];
      next[from] = other;
      next[to] = moved;
      return next;
    }
    case "depend":
      return rows.map((row) =>
        row.key === action.key && !row.dependsOn.includes(action.on) ? { ...row, dependsOn: [...row.dependsOn, action.on] } : row,
      );
    case "undepend":
      return rows.map((row) => (row.key === action.key ? { ...row, dependsOn: row.dependsOn.filter((dep) => dep !== action.on) } : row));
  }
}

const sameSet = (a: readonly string[], b: readonly string[]): boolean => a.length === b.length && a.every((item) => b.includes(item));

/** Whether a row differs from the same subtask in the version it was loaded from (what the user edited). */
function edited(base: DraftRow, row: DraftRow): boolean {
  return (
    base.title.trim() !== row.title.trim() ||
    base.brief !== row.brief ||
    base.model.trim() !== row.model.trim() ||
    !sameSet(base.dependsOn, row.dependsOn)
  );
}

/**
 * How many edits the user made on top of the proposal: rows added, rows removed, rows changed,
 * and one more when the order of the rows that stayed is different.
 */
export function countEdits(base: readonly DraftRow[], rows: readonly DraftRow[]): number {
  const baseByKey = new Map(base.map((row) => [row.key, row]));
  const kept = rows.filter((row) => baseByKey.has(row.key));
  const added = rows.length - kept.length;
  const removed = base.length - kept.length;
  const changed = kept.filter((row) => {
    const original = baseByKey.get(row.key);
    return original !== undefined && edited(original, row);
  }).length;
  const keptKeys = new Set(kept.map((row) => row.key));
  const sameOrder = base.filter((row) => keptKeys.has(row.key)).every((row, index) => kept[index]?.key === row.key);
  return added + removed + changed + (sameOrder ? 0 : 1);
}

// --- Changes against the approved plan ---------------------------------------------------------

/** The identity a row has in a diff: its ref, or its key for a row the user added. */
export const diffRef = (row: DraftRow): string => row.ref ?? row.key;

/**
 * What `rows` change against the approved plan `basis`, in the shape of the core's `PlanDiff`. It
 * stands in for the diff the core sent once the user has edited the proposal.
 */
export function diffAgainst(basis: readonly PlanSubtaskView[], rows: readonly DraftRow[]): PlanDiff {
  const basisRows = basis.map(rowOf);
  const basisByRef = new Map(basisRows.map((row) => [row.key, row]));
  const rowKeys = new Set(rows.map((row) => row.key));
  const named = (row: DraftRow): DiffSubtask => ({ ref: diffRef(row), title: row.title });

  const common = rows.filter((row) => basisByRef.has(row.key));
  const rankIn = (list: readonly DraftRow[], key: string): number =>
    list.filter((row) => basisByRef.has(row.key) && rowKeys.has(row.key)).findIndex((row) => row.key === key);

  const changed = common.flatMap((row) => {
    const old = basisByRef.get(row.key);
    if (old === undefined) {
      return [];
    }
    const fields: PlanField[] = [];
    if (old.title.trim() !== row.title.trim()) fields.push("title");
    if (old.brief !== row.brief) fields.push("brief");
    if (old.provider !== row.provider) fields.push("provider");
    if (old.model.trim() !== row.model.trim()) fields.push("model");
    if (!sameSet(old.dependsOn, row.dependsOn)) fields.push("depends_on");
    if (rankIn(basisRows, row.key) !== rankIn(rows, row.key)) fields.push("position");
    return fields.length === 0 ? [] : [{ ref: row.key, title: row.title, fields }];
  });

  return {
    added: rows.filter((row) => !basisByRef.has(row.key)).map(named),
    removed: basisRows.filter((row) => !rowKeys.has(row.key)).map(named),
    changed,
    rerun: rows.filter((row) => row.rerun).map(named),
  };
}

// --- Words of the dependencies ------------------------------------------------------------------

/** What a dependency is called in the Runs column and in the chips: its position in the plan, or its ref in a replan. */
export function dependencyLabel(rows: readonly DraftRow[], key: string, mode: "plan" | "replan"): string {
  const index = rows.findIndex((row) => row.key === key);
  const row = rows[index];
  if (row === undefined) {
    return key;
  }
  return mode === "plan" ? String(index + 1) : (row.ref ?? row.title);
}

// --- Errors by row ------------------------------------------------------------------------------

export interface RowErrors {
  title?: string;
  brief?: string;
  model?: string;
  /** Dependency problems, in the order of the dependencies. */
  dependencies: string[];
  /** Problems of fields the user does not edit (key, provider, rerun). */
  other: string[];
}

export interface ErrorsByRow {
  rows: readonly RowErrors[];
  /** Problems with the plan as a whole (`subtasks`), or with a field no row owns. */
  plan: string[];
}

const ROW_FIELD = /^subtasks\[(\d+)\]\.(.+)$/;

/** Sorts the field errors of a plan (`subtasks[2].title`) onto the rows they belong to. */
export function errorsByRow(errors: readonly FieldError[], rowCount: number): ErrorsByRow {
  const rows: RowErrors[] = Array.from({ length: rowCount }, () => ({ dependencies: [], other: [] }));
  const plan: string[] = [];
  for (const { field, message } of errors) {
    const match = ROW_FIELD.exec(field);
    const row = match === null ? undefined : rows[Number(match[1])];
    const name = match?.[2];
    if (row === undefined || name === undefined) {
      plan.push(message);
    } else if (name === "title" || name === "brief" || name === "model") {
      row[name] ??= message;
    } else if (name.startsWith("depends_on")) {
      row.dependencies.push(message);
    } else {
      row.other.push(message);
    }
  }
  return { rows, plan };
}
