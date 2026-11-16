// Builders of the diff wire types (`CodeDiff` and what wraps it) for the viewer's tests.

import type { ApplyFileDiff } from "../bindings/ApplyFileDiff";
import type { ChangeDiff } from "../bindings/ChangeDiff";
import type { CodeDiff } from "../bindings/CodeDiff";
import type { CodeDiffBody } from "../bindings/CodeDiffBody";
import type { CodeHunk } from "../bindings/CodeHunk";
import type { CodeLine } from "../bindings/CodeLine";
import type { CodeVersion } from "../bindings/CodeVersion";
import { applyConflict } from "./fixtures";

export type TextBody = Extract<CodeDiffBody, { kind: "text" }>;

type LineOverrides = Partial<Omit<CodeLine, "kind" | "text">>;

/** An unchanged line. */
export function ctx(oldNumber: number, newNumber: number, text: string, overrides: LineOverrides = {}): CodeLine {
  return {
    kind: "context",
    old_number: oldNumber,
    new_number: newNumber,
    text,
    cut: false,
    eol_only: false,
    marker: false,
    ...overrides,
  };
}

/** A line only the new version has. */
export function add(newNumber: number, text: string, overrides: LineOverrides = {}): CodeLine {
  return {
    kind: "added",
    old_number: null,
    new_number: newNumber,
    text,
    cut: false,
    eol_only: false,
    marker: false,
    ...overrides,
  };
}

/** A line only the old version has. */
export function rem(oldNumber: number, text: string, overrides: LineOverrides = {}): CodeLine {
  return {
    kind: "removed",
    old_number: oldNumber,
    new_number: null,
    text,
    cut: false,
    eol_only: false,
    marker: false,
    ...overrides,
  };
}

export function hunk(lines: CodeLine[], overrides: Partial<CodeHunk> = {}): CodeHunk {
  const olds = lines.flatMap((line) => (line.old_number === null ? [] : [line.old_number]));
  const news = lines.flatMap((line) => (line.new_number === null ? [] : [line.new_number]));
  return {
    old_start: olds[0] ?? 0,
    old_lines: olds.length,
    new_start: news[0] ?? 0,
    new_lines: news.length,
    folded_before: 0,
    lines,
    ...overrides,
  };
}

export function textBody(hunks: CodeHunk[], overrides: Partial<TextBody> = {}): TextBody {
  return {
    kind: "text",
    hunks,
    folded_after: 0,
    whole_file: false,
    whole_file_available: true,
    lines_cut: 0,
    replaced_characters: 0,
    old_no_final_newline: false,
    new_no_final_newline: false,
    ...overrides,
  };
}

export function version(size = 100, kind: CodeVersion["kind"] = "file"): CodeVersion {
  return { kind, size };
}

/** A diff of `path` with no body of interest: a modified file that is "no text change" unless given one. */
export function codeDiff(path: string, body: CodeDiffBody, overrides: Partial<CodeDiff> = {}): CodeDiff {
  return {
    path,
    old_path: null,
    change: "modified",
    old: version(),
    new: version(),
    mode: null,
    added: null,
    removed: null,
    body,
    ...overrides,
  };
}

/** A modified text file with two change blocks (a replaced line and an added one) and folds around them. */
export function textDiff(path = "src/report/csv.ts", overrides: Partial<CodeDiff> = {}): CodeDiff {
  return codeDiff(
    path,
    textBody(
      [
        hunk(
          [
            ctx(10, 10, "export function format(rows) {"),
            rem(11, "  return rows.join(',');"),
            add(11, "  return rows.map(escape).join(',');"),
            ctx(12, 12, "}"),
          ],
          { folded_before: 9 },
        ),
        hunk(
          [ctx(40, 40, "function escape(cell) {"), add(41, "  // quotes are doubled"), ctx(41, 42, "  return cell;")],
          { folded_before: 27 },
        ),
      ],
      { folded_after: 5 },
    ),
    { added: 2, removed: 1, ...overrides },
  );
}

/** A diff of `count` change blocks, each one added line between unchanged ones, one hunk per block. */
export function manyBlocksDiff(count: number, path = "src/many.ts"): CodeDiff {
  const hunks: CodeHunk[] = [];
  for (let i = 0; i < count; i++) {
    const at = i * 20 + 1;
    hunks.push(hunk([ctx(at, at, `before ${String(i)}`), add(at + 1, `added ${String(i)}`), ctx(at + 1, at + 2, `after ${String(i)}`)], {
      folded_before: i === 0 ? 0 : 17,
    }));
  }
  return codeDiff(path, textBody(hunks), { added: count, removed: 0 });
}

export function applyFileDiff(path: string, diff: CodeDiff, overrides: Partial<ApplyFileDiff> = {}): ApplyFileDiff {
  return { path, as_of: 5_000, view: { kind: "write", diff, combined: false }, ...overrides };
}

export function conflictFileDiff(path: string): ApplyFileDiff {
  const diff = textDiff(path);
  return {
    path,
    as_of: 5_000,
    view: {
      kind: "conflict",
      conflict: applyConflict(path),
      yours: diff,
      agents: diff,
      markers: { kind: "with_markers", diff, marker_lines: 3 },
    },
  };
}

export function changeDiff(diff: CodeDiff, overrides: Partial<ChangeDiff> = {}): ChangeDiff {
  return { diff, read_from: { kind: "worktree" }, uncommitted_unavailable: false, ...overrides };
}
