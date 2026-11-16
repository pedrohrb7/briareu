// Pure model of the code viewer (spec Design 16.9): flattens a text diff into rows, finds the
// change blocks for Previous and Next, and makes text safe to show. No React, no DOM.

import type { CodeDiff } from "../../bindings/CodeDiff";
import type { CodeDiffBody } from "../../bindings/CodeDiffBody";
import type { CodeLine } from "../../bindings/CodeLine";
import type { FolderRef } from "../../bindings/FolderRef";
import {
  CONFLICT_MARKER_TAG,
  LINE_CUT_TAG,
  LINE_ENDING_TAG,
  NEW_NO_NEWLINE,
  OLD_NO_NEWLINE,
  SPOKEN_ADDED,
  SPOKEN_CONTEXT,
  SPOKEN_MARKER,
  SPOKEN_REMOVED,
  foldLabel,
  spokenBlock,
} from "./messages";

export type TextBody = Extract<CodeDiffBody, { kind: "text" }>;

export interface LineRow {
  kind: "line";
  key: string;
  line: CodeLine;
  /** The text with control and bidirectional characters made visible. */
  display: string;
  /** The words a screen reader says before the line: "Added, line 41:". */
  spoken: string;
  /** The block announcement on the first changed line of a block: "Change 2 of 5, lines 40 to 61". */
  blockSpoken: string | null;
  /** Short tags after the code ("conflict marker"), never part of a copy. */
  tags: readonly string[];
  /** The change block this line belongs to; `null` for context. */
  block: number | null;
  firstOfBlock: boolean;
  lastOfBlock: boolean;
}

export interface FoldRow {
  kind: "fold";
  key: string;
  count: number;
  label: string;
}

export interface NoteRow {
  kind: "note";
  key: string;
  text: string;
}

export type DiffRow = LineRow | FoldRow | NoteRow;

export interface TextModel {
  rows: readonly DiffRow[];
  /** The index of the first row of every change block, in order. */
  blocks: readonly number[];
  /** The width in columns of the longest displayed line, for the width of the scroll area. */
  maxChars: number;
}

const PLACEHOLDER = (code: number): string => `<U+${code.toString(16).toUpperCase().padStart(4, "0")}>`;

/** Characters that change how text is drawn or read without being visible. */
const INVISIBLE = new Set([
  0x061c, 0x200b, 0x200c, 0x200d, 0x200e, 0x200f, 0x202a, 0x202b, 0x202c, 0x202d, 0x202e, 0x2060, 0x2066, 0x2067,
  0x2068, 0x2069, 0xfeff,
]);

/**
 * Makes a line safe to show: C0 controls and DEL become their pictures of the U+2400 block, C1
 * controls and the bidirectional or zero-width characters become `<U+202E>`. A tab stays a tab.
 */
export function visibleText(text: string): string {
  let out = "";
  for (const char of text) {
    const code = char.codePointAt(0) ?? 0;
    if (code === 0x09) {
      out += char;
    } else if (code < 0x20) {
      out += String.fromCodePoint(0x2400 + code);
    } else if (code === 0x7f) {
      out += "␡";
    } else if ((code >= 0x80 && code <= 0x9f) || INVISIBLE.has(code)) {
      out += PLACEHOLDER(code);
    } else {
      out += char;
    }
  }
  return out;
}

/** East Asian Wide and Fullwidth blocks (and the emoji planes), drawn two columns wide. */
const WIDE: readonly (readonly [number, number])[] = [
  [0x1100, 0x115f],
  [0x2e80, 0x303e],
  [0x3041, 0x33ff],
  [0x3400, 0x4dbf],
  [0x4e00, 0x9fff],
  [0xa000, 0xa4cf],
  [0xac00, 0xd7a3],
  [0xf900, 0xfaff],
  [0xfe30, 0xfe6f],
  [0xff00, 0xff60],
  [0xffe0, 0xffe6],
  [0x1f300, 0x1f64f],
  [0x1f900, 0x1f9ff],
  [0x20000, 0x3fffd],
];

/** The tab size of the code region (`CodeRegion.module.css`). */
const TAB_COLUMNS = 4;

/** The columns a displayed line takes in a monospace font: a tab is 4, a wide character 2. */
export function columnsOf(text: string): number {
  let columns = 0;
  for (const char of text) {
    const code = char.codePointAt(0) ?? 0;
    if (code === 0x09) {
      columns += TAB_COLUMNS;
    } else {
      columns += WIDE.some(([from, to]) => code >= from && code <= to) ? 2 : 1;
    }
  }
  return columns;
}

function spokenLine(line: CodeLine): string {
  if (line.kind === "added") {
    return (line.marker ? SPOKEN_MARKER : SPOKEN_ADDED)(line.new_number);
  }
  if (line.kind === "removed") {
    return SPOKEN_REMOVED(line.old_number);
  }
  return SPOKEN_CONTEXT(line.new_number ?? line.old_number);
}

function tagsOf(line: CodeLine): string[] {
  const tags: string[] = [];
  if (line.marker) {
    tags.push(CONFLICT_MARKER_TAG);
  }
  if (line.eol_only) {
    tags.push(LINE_ENDING_TAG);
  }
  if (line.cut) {
    tags.push(LINE_CUT_TAG);
  }
  return tags;
}

/** The row index ranges of every change block: runs of added or removed lines, not broken by a fold. */
export function buildTextModel(body: TextBody): TextModel {
  const rows: DiffRow[] = [];
  let maxChars = 0;
  const ranges: { start: number; end: number }[] = [];
  let open: { start: number; end: number } | null = null;

  body.hunks.forEach((hunk, h) => {
    if (hunk.folded_before > 0) {
      rows.push({ kind: "fold", key: `fold-${String(h)}`, count: hunk.folded_before, label: foldLabel(hunk.folded_before) });
      open = null;
    }
    hunk.lines.forEach((line, l) => {
      const changed = line.kind !== "context";
      const display = visibleText(line.text);
      maxChars = Math.max(maxChars, columnsOf(display));
      if (changed) {
        if (open === null) {
          open = { start: rows.length, end: rows.length };
          ranges.push(open);
        }
        open.end = rows.length;
      } else {
        open = null;
      }
      rows.push({
        kind: "line",
        key: `${String(h)}-${String(l)}`,
        line,
        display,
        spoken: spokenLine(line),
        blockSpoken: null,
        tags: tagsOf(line),
        block: null,
        firstOfBlock: false,
        lastOfBlock: false,
      });
    });
  });

  if (body.folded_after > 0) {
    rows.push({ kind: "fold", key: "fold-end", count: body.folded_after, label: foldLabel(body.folded_after) });
  }
  if (body.old_no_final_newline) {
    rows.push({ kind: "note", key: "note-old", text: OLD_NO_NEWLINE });
  }
  if (body.new_no_final_newline) {
    rows.push({ kind: "note", key: "note-new", text: NEW_NO_NEWLINE });
  }

  ranges.forEach((range, block) => {
    for (let i = range.start; i <= range.end; i++) {
      const row = rows[i];
      if (row?.kind !== "line") {
        continue;
      }
      row.block = block;
      row.firstOfBlock = i === range.start;
      row.lastOfBlock = i === range.end;
      if (i === range.start) {
        const first = row.line.new_number ?? row.line.old_number;
        const lastRow = rows[range.end];
        const last = lastRow?.kind === "line" ? (lastRow.line.new_number ?? lastRow.line.old_number) : first;
        row.blockSpoken = spokenBlock(block, ranges.length, first, last);
      }
    }
  });

  return { rows, blocks: ranges.map((range) => range.start), maxChars };
}

/** The next block index from `current` (`null`: none yet), wrapping at the ends; `null` without blocks. */
export function stepBlock(current: number | null, total: number, direction: 1 | -1): number | null {
  if (total === 0) {
    return null;
  }
  if (current === null) {
    return direction === 1 ? 0 : total - 1;
  }
  return (current + direction + total) % total;
}

/** A stable identity of a folder reference, to show one button per distinct folder. */
export function folderKey(folder: FolderRef): string {
  return folder.kind === "worker" ? `worker:${folder.worker_id}` : folder.kind;
}

/** The distinct folders a "too large" body points at, the version after the change first. */
export function folderRefs(body: Extract<CodeDiffBody, { kind: "too_large" }>): FolderRef[] {
  const seen = new Set<string>();
  const refs: FolderRef[] = [];
  for (const folder of [body.new_folder, body.old_folder]) {
    if (folder !== null && !seen.has(folderKey(folder))) {
      seen.add(folderKey(folder));
      refs.push(folder);
    }
  }
  return refs;
}

/** Whether the header carries the permission line (when it is not the whole message of the body). */
export function modeInHeader(diff: CodeDiff): boolean {
  return diff.mode !== null && !(diff.body.kind === "no_text_change" && diff.change !== "renamed");
}
