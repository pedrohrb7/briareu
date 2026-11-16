// What a notice of Needs you says (spec Design 8.2 and 10): shared by the row, the opened card and
// the notification title. Pure; the words are in messages.ts.

import type { NoticeView } from "../../bindings/NoticeView";
import type { DotKind } from "../../ui/Dot";
import { visibleText } from "../diff/diffModel";
import * as t from "./messages";

export interface NoticeContent {
  dot: DotKind;
  title: string;
  /** The words after the title in a one-line row. */
  rowText: string | null;
  /** The paragraph of the opened card. */
  text: string | null;
  /** Lines under the paragraph: the changes of the repository. */
  lines: string[];
  /** The files that hold markers. */
  files: string[];
  /** There is more to read than the row shows: the row offers Show when several items wait. */
  detail: boolean;
}

/** The notice as the user reads it; `who` names the worker or the leader it is about ("s2", "the leader"). */
export function noticeContent(notice: NoticeView, who: string): NoticeContent {
  switch (notice.kind) {
    case "conflict_markers":
      return {
        dot: "warning",
        title: t.markersTitle(notice.files.length, notice.created_at),
        rowText: null,
        text: t.MARKERS_TEXT,
        lines: [],
        files: notice.files.map(visibleText),
        detail: true,
      };
    case "git_remote_command":
      return {
        dot: "info",
        title: t.remoteTitle(who),
        rowText: notice.command === null ? null : visibleText(notice.command),
        text: t.REMOTE_TEXT,
        lines: [],
        files: [],
        detail: false,
      };
    case "repository_changed":
      return {
        dot: "warning",
        title: t.repositoryChangedTitle(who),
        rowText: null,
        text: t.REPOSITORY_CHANGED_TEXT,
        lines: [...notice.refs.map(t.refChangeLine), ...(notice.head === null ? [] : [t.headChangeLine(notice.head)])],
        files: [],
        detail: true,
      };
    case "repository_unchecked":
      return {
        dot: "warning",
        title: t.repositoryUncheckedTitle(who, notice.message),
        rowText: null,
        text: null,
        lines: [],
        files: [],
        detail: false,
      };
  }
}

/** The title of the system notification of a notice (the kind is unknown until the rows are held). */
export function noticeNotificationTitle(kind: NoticeView["kind"] | null): string {
  switch (kind) {
    case "conflict_markers":
      return "Conflict markers to resolve";
    case "git_remote_command":
      return "A git command ran";
    case "repository_changed":
      return "Your repository changed";
    case "repository_unchecked":
      return "Repository not checked";
    case null:
      return "Needs your attention";
  }
}
