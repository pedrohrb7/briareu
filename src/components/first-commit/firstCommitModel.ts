// The first commit dialog's state, pure (spec Design 17.10): which step it is on, the typed
// identity (kept across previews), the tick of rule 72 (cleared on every preview), when an error
// shows, and the tree's rows. No copy lives here; `messages.ts` owns the words.

import type { FirstCommitBlocker } from "../../bindings/FirstCommitBlocker";
import type { FirstCommitEntry } from "../../bindings/FirstCommitEntry";
import type { FirstCommitFailure } from "../../bindings/FirstCommitFailure";
import type { FirstCommitPreview } from "../../bindings/FirstCommitPreview";
import type { FlaggedEntry } from "../../bindings/FlaggedEntry";
import type { FlagKind } from "../../bindings/FlagKind";
import type { MakeFirstCommitParams } from "../../bindings/MakeFirstCommitParams";
import { identityErrors, identityValid, trimmedIdentity, type Identity, type IdentityErrors } from "../../lib/firstCommit";

export type IdentityField = keyof Identity;

/** Why the dialog is on its error step. */
export type Problem =
  | { kind: "failed"; failure: FirstCommitFailure }
  | { kind: "blocked"; blocker: FirstCommitBlocker }
  /** The core no longer has the preview (`preview_expired`). */
  | { kind: "expired" }
  | { kind: "unknown"; message: string };

export interface DialogState {
  step: "loading" | "preview" | "committing" | "error";
  /** On `preview` and `committing`. */
  preview: FirstCommitPreview | null;
  /** The banner "The folder changed since the preview". */
  changed: boolean;
  /** "I checked these files" (rule 72): unticked on every preview. */
  checked: boolean;
  /** `null` until the first preview fills it from git; the user's typing is never replaced after that. */
  identity: Identity | null;
  /** Whether a field's error shows: after it loses focus, or when the user tries to confirm. */
  shown: Record<IdentityField, boolean>;
  problem: Problem | null;
}

export const INITIAL: DialogState = {
  step: "loading",
  preview: null,
  changed: false,
  checked: false,
  identity: null,
  shown: { name: false, email: false },
  problem: null,
};

/** A new preview arrived: the first one, a Refresh, or the `changed` outcome of a confirmation. */
export function previewLoaded(state: DialogState, preview: FirstCommitPreview, changed: boolean): DialogState {
  return {
    ...state,
    step: "preview",
    preview,
    changed,
    checked: false,
    identity: state.identity ?? { name: preview.identity.name ?? "", email: preview.identity.email ?? "" },
    problem: null,
  };
}

/** Refresh and Try again: read the folder again, keeping what the user typed. */
export function reloading(state: DialogState): DialogState {
  return { ...state, step: "loading", preview: null, changed: false, checked: false, problem: null };
}

export function failedWith(state: DialogState, problem: Problem): DialogState {
  return { ...state, step: "error", preview: null, changed: false, checked: false, problem };
}

export function edited(state: DialogState, field: IdentityField, value: string): DialogState {
  const identity = state.identity ?? { name: "", email: "" };
  return { ...state, identity: { ...identity, [field]: value } };
}

/** The field lost focus: its error may show. */
export function blurred(state: DialogState, field: IdentityField): DialogState {
  return state.shown[field] ? state : { ...state, shown: { ...state.shown, [field]: true } };
}

/** The user tried to confirm (Enter in a field): every error shows. */
export function attempted(state: DialogState): DialogState {
  return { ...state, shown: { name: true, email: true } };
}

export function ticked(state: DialogState, checked: boolean): DialogState {
  return { ...state, checked };
}

/** Nothing would be committed (an empty folder, or every file ignored): the empty state replaces the list. */
export function isEmptyCommit(preview: FirstCommitPreview): boolean {
  return preview.files === 0;
}

/** Anything flagged needs the tick (rule 72). */
export function needsTick(preview: FirstCommitPreview): boolean {
  return preview.flagged.length > 0;
}

/** The identity errors that show now. */
export function visibleErrors(state: DialogState): IdentityErrors {
  const errors = identityErrors(state.identity ?? { name: "", email: "" });
  return { name: state.shown.name ? errors.name : null, email: state.shown.email ? errors.email : null };
}

/** The confirmation is on only for a valid identity and, when something is flagged, the tick (rule 72). */
export function canConfirm(state: DialogState): boolean {
  if (state.step !== "preview" || state.preview === null || state.identity === null) {
    return false;
  }
  return identityValid(state.identity) && (!needsTick(state.preview) || state.checked);
}

/** The confirmation, or `null` when it is not allowed; the step moves to `committing`. */
export function confirmed(state: DialogState, folder: string): { state: DialogState; params: MakeFirstCommitParams } | null {
  if (!canConfirm(state) || state.preview === null || state.identity === null) {
    return null;
  }
  const { name, email } = trimmedIdentity(state.identity);
  return {
    state: { ...state, step: "committing" },
    params: { folder, token: state.preview.token, name, email, files_checked: state.checked },
  };
}

// --- Sizes -------------------------------------------------------------------------------------

const LARGE_FILE_BYTES = 52_428_800;
const GIBIBYTE = 1_073_741_824;
const decimal = new Intl.NumberFormat("en-US", { minimumFractionDigits: 1, maximumFractionDigits: 1 });
const whole = new Intl.NumberFormat("en-US", { maximumFractionDigits: 0 });

/**
 * A size as the approved prototype draws it: "214 B", "3.2 KB", "388 KB", "1.2 GB" (units of 1024,
 * one decimal below 10, none above). Sizes from the large-file threshold (50 MiB, the number the
 * flags and their reasons name) up to 1 GiB are written in MiB ("72 MiB" for the `backup/` folder
 * row), so a row reads in the same unit as the threshold it is near; below it MB, from 1 GiB GB.
 * `mebibytes` forces MiB for the flagged large file itself, whatever its size. `lib/format.ts` has
 * no such form (`formatFileSize` writes "388.0 KB" and "214 bytes").
 */
export function formatEntrySize(bytes: number, mebibytes = false): string {
  const size = Math.max(0, Math.floor(bytes));
  if (mebibytes || (size >= LARGE_FILE_BYTES && size < GIBIBYTE)) {
    return `${whole.format(size / 1_048_576)} MiB`;
  }
  if (size < 1024) {
    return `${whole.format(size)} B`;
  }
  const units = ["KB", "MB", "GB"] as const;
  let value = size / 1024;
  for (const [index, unit] of units.entries()) {
    const rounded = value < 10 ? Math.round(value * 10) / 10 : Math.round(value);
    if (rounded < 1024 || index === units.length - 1) {
      return `${value < 10 ? decimal.format(value) : whole.format(value)} ${unit}`;
    }
    value /= 1024;
  }
  return `${whole.format(size)} B`;
}

// --- The tree ----------------------------------------------------------------------------------

/** What `getFirstCommitEntries` gave for a folder, or why it did not. */
export type ChildState =
  | { status: "loading" }
  | { status: "loaded"; entries: readonly FirstCommitEntry[] }
  | { status: "expired" }
  | { status: "failed" };

export type TreeRow =
  | {
      kind: "entry";
      key: string;
      entry: FirstCommitEntry;
      /** 0 for the top level. */
      level: number;
      /** The folder's key, `null` at the top. */
      parent: string | null;
      /** Position among its siblings, 1-based, and how many there are. */
      position: number;
      siblings: number;
      /** `null` for anything that is not a folder. */
      expanded: boolean | null;
    }
  | { kind: "status"; key: string; level: number; parent: string; status: "loading" | "expired" | "failed" };

/** The rows on screen: the top level, and under every expanded folder its children or a status row. */
export function flattenTree(
  top: readonly FirstCommitEntry[],
  expanded: ReadonlySet<string>,
  children: ReadonlyMap<string, ChildState>,
): TreeRow[] {
  const rows: TreeRow[] = [];
  const walk = (entries: readonly FirstCommitEntry[], level: number, parent: string | null): void => {
    entries.forEach((entry, index) => {
      const isFolder = entry.kind === "folder";
      const open = isFolder && expanded.has(entry.path);
      rows.push({
        kind: "entry",
        key: entry.path,
        entry,
        level,
        parent,
        position: index + 1,
        siblings: entries.length,
        expanded: isFolder ? open : null,
      });
      if (!open) {
        return;
      }
      const state = children.get(entry.path) ?? { status: "loading" as const };
      if (state.status === "loaded") {
        walk(state.entries, level + 1, entry.path);
      } else {
        rows.push({ kind: "status", key: `${entry.path}\u0000status`, level: level + 1, parent: entry.path, status: state.status });
      }
    });
  };
  walk(top, 0, null);
  return rows;
}

/** The warning of each flagged path, for the tree's rows (an exact path: a folder holding a flagged file is not flagged). */
export function flagsByPath(flagged: readonly FlaggedEntry[]): ReadonlyMap<string, FlagKind> {
  const map = new Map<string, FlagKind>();
  for (const item of flagged) {
    if (item.path !== null) {
      map.set(item.path, item.kind);
    }
  }
  return map;
}
