// The states of the apply dialog and their transitions (spec Design 10 and 16.6, plan rules 27,
// 41 and 52 to 56). Pure: the dialog calls the store and feeds the answers in.

import type { ApiError } from "../../bindings/ApiError";
import type { ApplyBlocker } from "../../bindings/ApplyBlocker";
import type { ApplyConflict } from "../../bindings/ApplyConflict";
import type { ApplyOutcome } from "../../bindings/ApplyOutcome";
import type { ApplyPreview } from "../../bindings/ApplyPreview";
import type { ApplyView } from "../../bindings/ApplyView";
import type { MarkersConfirmation } from "../../bindings/MarkersConfirmation";
import type { DiffFileItem } from "../diff/DiffFileList";
import {
  conflictSentence,
  COMBINED_WITH_YOURS,
  GROUP_ADDED,
  GROUP_CHANGED,
  GROUP_DELETED,
  GROUP_RENAMED,
  GROUP_UNCHANGED,
  RESOLUTION_KEEPS_YOURS,
  RESOLUTION_MARKERS,
  agentsVersionCaption,
} from "./messages";
import { joinFacts } from "../../lib/format";

/** Why the dialog shows an error instead of a preview. */
export interface Failure {
  code: ApiError["code"];
  message: string;
  blocker: ApplyBlocker | null;
  /** The preview is out of date: Refresh is the answer (rule 41). */
  expired: boolean;
  /** An apply that started and was rolled back: the view says how. */
  failed: ApplyView | null;
}

/** A line above the dialog's content, from the outcome that led to the state. */
export type Banner =
  | { kind: "changed"; branch: string | null | undefined; at: number }
  | { kind: "confirmation_void"; at: number };

export type ApplyState =
  | { step: "loading" }
  | { step: "error"; failure: Failure }
  | { step: "preview"; preview: ApplyPreview; banner: Banner | null }
  | { step: "conflicts"; preview: ApplyPreview; banner: Banner | null }
  | { step: "confirm_markers"; preview: ApplyPreview }
  /** `from` is where Back would return if the apply ended without writing. */
  | { step: "applying"; preview: ApplyPreview; from: "preview" | "confirm_markers"; confirmation: MarkersConfirmation | null };

export const INITIAL: ApplyState = { step: "loading" };

export function failureOf(error: ApiError): Failure {
  const blocker = error.details?.kind === "apply_blocked" ? error.details.blocker : null;
  const failed = error.details?.kind === "apply_failed" ? error.details.apply : null;
  return { code: error.code, message: error.message, blocker, expired: error.code === "preview_expired", failed };
}

/** The preview as the first step: conflicts stop at their own step (rule 9). */
export function loaded(preview: ApplyPreview): ApplyState {
  return preview.conflicts.length > 0 ? { step: "conflicts", preview, banner: null } : { step: "preview", preview, banner: null };
}

export function failed(failure: Failure): ApplyState {
  return { step: "error", failure };
}

export function refresh(): ApplyState {
  return INITIAL;
}

/** Review conflict markers: only the conflicts state opens the confirmation (rule 52). */
export function review(state: ApplyState): ApplyState {
  return state.step === "conflicts" ? { step: "confirm_markers", preview: state.preview } : state;
}

/** Back and Escape of the confirmation step write nothing (rule 54). */
export function back(state: ApplyState): ApplyState {
  return state.step === "confirm_markers" ? { step: "conflicts", preview: state.preview, banner: null } : state;
}

/** The groups the confirmation counts, and the counts it sends (Design 16.6). */
export function groupsOf(conflicts: readonly ApplyConflict[]): { withMarkers: ApplyConflict[]; keepYours: ApplyConflict[] } {
  return {
    withMarkers: conflicts.filter((conflict) => conflict.resolution === "markers"),
    keepYours: conflicts.filter((conflict) => conflict.resolution !== "markers"),
  };
}

export function confirmationOf(preview: ApplyPreview): MarkersConfirmation {
  const groups = groupsOf(preview.conflicts);
  return { with_markers: groups.withMarkers.length, keep_yours: groups.keepYours.length };
}

/** The apply starts: from the preview (no confirmation) or from the confirmation step (the counts). */
export function started(state: ApplyState): { state: ApplyState; confirmation: MarkersConfirmation | null } {
  if (state.step === "preview") {
    return { state: { step: "applying", preview: state.preview, from: "preview", confirmation: null }, confirmation: null };
  }
  if (state.step === "confirm_markers") {
    const confirmation = confirmationOf(state.preview);
    return { state: { step: "applying", preview: state.preview, from: "confirm_markers", confirmation }, confirmation };
  }
  return { state, confirmation: null };
}

export type Settled = { done: ApplyView } | { state: ApplyState };

/**
 * What an outcome does. `changed` shows the new preview with a banner, and a confirmation never
 * carries over (rule 56): a new preview with conflicts needs the step again.
 */
export function settled(state: ApplyState, outcome: ApplyOutcome, now: number): Settled {
  if (outcome.outcome === "applied") {
    return { done: outcome.apply };
  }
  const preview = outcome.preview;
  const before = state.step === "applying" ? state.preview : null;
  const confirming = state.step === "applying" && state.from === "confirm_markers";
  if (outcome.outcome === "changed") {
    if (preview.conflicts.length > 0) {
      const banner: Banner = confirming
        ? { kind: "confirmation_void", at: preview.as_of }
        : { kind: "changed", branch: branchChange(before, preview), at: now };
      return { state: { step: "conflicts", preview, banner } };
    }
    return { state: { step: "preview", preview, banner: { kind: "changed", branch: branchChange(before, preview), at: now } } };
  }
  return { state: { step: "conflicts", preview, banner: null } };
}

/** The folder's branch when it is not the one the old preview saw; `undefined` when unchanged. */
function branchChange(before: ApplyPreview | null, now: ApplyPreview): string | null | undefined {
  return before !== null && before.folder_branch !== now.folder_branch ? now.folder_branch : undefined;
}

// --- Files -------------------------------------------------------------------------------------

const GROUP_ORDER = [GROUP_ADDED, GROUP_CHANGED, GROUP_DELETED, GROUP_RENAMED, GROUP_UNCHANGED];

/** The file list of a preview: the written files by kind, then "Already in your folder". */
export function previewItems(preview: ApplyPreview): DiffFileItem[] {
  const items: DiffFileItem[] = preview.files.map((file) => {
    const kind = file.change === "mode_changed" ? "modified" : file.change;
    const group =
      file.change === "added"
        ? GROUP_ADDED
        : file.change === "deleted"
          ? GROUP_DELETED
          : file.change === "renamed"
            ? GROUP_RENAMED
            : GROUP_CHANGED;
    return {
      path: file.path,
      oldPath: file.old_path,
      kind,
      group,
      ...(file.combined ? { caption: COMBINED_WITH_YOURS } : {}),
    };
  });
  for (const path of preview.unchanged) {
    items.push({ path, kind: "unchanged", group: GROUP_UNCHANGED });
  }
  return items
    .map((item, index) => ({ item, index }))
    .sort((a, b) => GROUP_ORDER.indexOf(a.item.group ?? "") - GROUP_ORDER.indexOf(b.item.group ?? "") || a.index - b.index)
    .map(({ item }) => item);
}

/** The conflicting files of the conflicts state, with what both sides did. */
export function conflictItems(conflicts: readonly ApplyConflict[], group: string): DiffFileItem[] {
  return conflicts.map((conflict) => ({
    path: conflict.path,
    oldPath: conflict.old_path,
    kind: "conflict",
    group,
    caption: joinFacts([conflict.resolution === "markers" ? RESOLUTION_MARKERS : RESOLUTION_KEEPS_YOURS, conflictSentence(conflict)]),
  }));
}

/** The files of the confirmation step: those that get markers, then those that keep yours. */
export function confirmItems(preview: ApplyPreview, withMarkersGroup: string, keepGroup: string): DiffFileItem[] {
  const groups = groupsOf(preview.conflicts);
  return [
    ...groups.withMarkers.map((conflict): DiffFileItem => ({ path: conflict.path, oldPath: conflict.old_path, kind: "conflict", group: withMarkersGroup })),
    ...groups.keepYours.map(
      (conflict): DiffFileItem => ({
        path: conflict.path,
        oldPath: conflict.old_path,
        kind: "conflict",
        group: keepGroup,
        caption: agentsVersionCaption(conflict.agent_version),
      }),
    ),
  ];
}

/** The path the confirmation step opens: the first that gets markers, else the first that keeps yours. */
export function firstToReview(preview: ApplyPreview): string | null {
  const groups = groupsOf(preview.conflicts);
  return groups.withMarkers[0]?.path ?? groups.keepYours[0]?.path ?? null;
}

/**
 * The latest undo that left files as they were (rule 13), if any: the manual header offers its
 * result again after the toast that carried "Show files" is gone.
 */
export function latestUndoWithLeft(applies: readonly ApplyView[] | undefined): ApplyView | null {
  let latest: ApplyView | null = null;
  for (const apply of applies ?? []) {
    if (apply.undone_at === null || apply.undo === null) {
      continue;
    }
    if (latest === null || apply.undone_at >= (latest.undone_at ?? 0)) {
      latest = apply;
    }
  }
  return latest !== null && (latest.undo?.left.length ?? 0) > 0 ? latest : null;
}
