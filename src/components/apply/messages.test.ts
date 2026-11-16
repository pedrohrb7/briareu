import { describe, expect, it } from "vitest";

import type { ApplyBlocker } from "../../bindings/ApplyBlocker";
import type { ConflictKind } from "../../bindings/ConflictKind";
import { applyConflict, applyView } from "../../test/fixtures";
import { noticeContent, noticeNotificationTitle } from "./noticeContent";
import { notice } from "../../test/fixtures";
import {
  agentsVersionAt,
  appliedCounts,
  appliedToast,
  blockerText,
  bringsText,
  confirmCaption,
  conflictSentence,
  folderName,
  headChangeLine,
  refChangeLine,
  rolledBackWithLeft,
  undidToast,
} from "./messages";

describe("blockerText", () => {
  const blockers: ApplyBlocker[] = [
    { kind: "repo_missing" },
    { kind: "not_a_repository" },
    { kind: "bare_repository" },
    { kind: "operation_in_progress", operation: "merge" },
    { kind: "nothing_to_apply" },
    { kind: "apply_in_progress" },
    { kind: "not_applicable", reason: "it failed" },
    { kind: "result_unavailable" },
    { kind: "unsafe_path", path: "../x" },
    { kind: "not_last_apply" },
    { kind: "already_undone" },
  ];

  it("has a sentence per blocker, and names the operation, the reason or the path the core gave", () => {
    for (const blocker of blockers) {
      expect(blockerText(blocker)).not.toBe("");
    }
    expect(blockerText({ kind: "not_applicable", reason: "it failed" })).toContain("it failed");
    expect(blockerText({ kind: "operation_in_progress", operation: "merge" })).toContain("A merge is in progress");
    expect(blockerText({ kind: "unsafe_path", path: "../x" })).toContain("../x");
  });
});

describe("paths in sentences (bidi spoofing)", () => {
  it("draws a U+202E as a placeholder in the blocker, the caption and the folder name", () => {
    expect(blockerText({ kind: "unsafe_path", path: "a\u202Eb" })).toContain("a<U+202E>b");
    expect(blockerText({ kind: "not_applicable", reason: "x\u202Ey" })).toContain("x<U+202E>y");
    expect(confirmCaption("a\u202Eb")).toContain("a<U+202E>b");
    expect(folderName("/home/u/sa\u202Eles")).toBe("sa<U+202E>les");
    expect(rolledBackWithLeft(["a\u202Eb", "c"])).toContain("a<U+202E>b");
  });
});

describe("conflictSentence", () => {
  const kinds: ConflictKind[] = [
    "same_lines",
    "both_added",
    "deleted_by_you",
    "deleted_by_agent",
    "renamed_by_you",
    "renamed_by_agent",
    "binary",
    "mode",
    "submodule",
    "file_directory",
    "ignored_file",
    "symlink_in_path",
    "case_clash",
    "outside_sparse",
  ];

  it("says something for every kind, naming the new name of a rename", () => {
    for (const kind of kinds) {
      expect(conflictSentence(applyConflict("a", { kind }))).not.toBe("");
    }
    expect(conflictSentence(applyConflict("a", { kind: "renamed_by_you", yours: { action: "renamed", to: "b.ts" } }))).toBe(
      "You renamed it to b.ts, and the agents changed it.",
    );
    expect(conflictSentence(applyConflict("a", { kind: "renamed_by_agent", agent: { action: "renamed", to: "c.ts" } }))).toBe(
      "The agents renamed it to c.ts, and you changed it.",
    );
  });
});

describe("the sentences of an apply", () => {
  it("counts the files written and those with markers, not those that kept yours", () => {
    const apply = applyView("a1", "o1", {
      folder: "/home/user/sales/",
      files: [
        { path: "a", old_path: null, change: "added", outcome: "written", agent_version: null },
        { path: "b", old_path: null, change: "modified", outcome: "combined", agent_version: null },
        { path: "c", old_path: null, change: "modified", outcome: "conflict_markers", agent_version: null },
        { path: "d", old_path: null, change: "deleted", outcome: "kept_yours", agent_version: null },
        { path: "e", old_path: null, change: "modified", outcome: "unchanged", agent_version: null },
      ],
    });
    expect(appliedCounts(apply)).toEqual({ changed: 3, withMarkers: 1, keptYours: 1 });
    expect(appliedToast(apply)).toBe("Applied 1 subtask to sales (main): 3 files changed, 1 with conflict markers.");
    expect(appliedToast({ ...apply, folder_branch: null })).toContain("(detached HEAD)");
    expect(folderName("/home/user/sales/")).toBe("sales");
  });

  it("says how many files an undo restored and left", () => {
    expect(undidToast(applyView("a1", "o1", { undo: { restored: ["a", "b"], left: [{ path: "c", reason: "staged" }] } }))).toBe(
      "Undid the apply of 1 subtask: 2 files restored, 1 left as they are.",
    );
  });

  it("brings subtasks by name, and a manual result by its title", () => {
    const subtasks = [
      { task_id: "t1", ref: "s1", title: "A", accept_commit: null },
      { task_id: "t2", ref: "s2", title: "B", accept_commit: null },
    ];
    expect(bringsText(false, subtasks, 3)).toBe("Brings 2 subtasks: s1 A and s2 B.");
    expect(bringsText(false, subtasks.slice(0, 1), 1)).toBe("Brings 1 subtask: s1 A.");
    expect(bringsText(true, [{ task_id: "t", ref: null, title: "YAML", accept_commit: null }], 1)).toContain("Brings the result of YAML: 1 changed file,");
  });
});

describe("repository changes (Design 8.2)", () => {
  it("writes one line per kind of change, with branch names without refs/heads and ids cut to 7", () => {
    expect(refChangeLine({ name: "refs/heads/main", change: "moved", from: "4f2a91c0000", to: "9e01b7a0000" })).toBe("main moved 4f2a91c -> 9e01b7a");
    expect(refChangeLine({ name: "refs/heads/brandnew", change: "created", from: null, to: "9e01b7a" })).toBe("New branch brandnew");
    expect(refChangeLine({ name: "refs/tags/v1", change: "created", from: null, to: "9e01b7a" })).toBe("New tag v1");
    expect(refChangeLine({ name: "refs/heads/old", change: "deleted", from: "1", to: null })).toBe("Branch old deleted");
    expect(refChangeLine({ name: "refs/heads/other-new", change: "broken", from: null, to: null })).toBe("Broken ref other-new");
    expect(headChangeLine({ from: "refs/heads/main", to: "refs/heads/other" })).toBe("HEAD now points at other (was main)");
    expect(headChangeLine({ from: "refs/heads/main", to: "9e01b7a0000" })).toBe("HEAD now points at 9e01b7a (was main)");
  });
});

describe("noticeContent", () => {
  it("shows details for the kinds that have them, and none for the one-liners", () => {
    expect(noticeContent(notice("n", "o1"), "s1").detail).toBe(true);
    expect(noticeContent(notice("n", "o1", { kind: "repository_changed", files: [] }), "s1").detail).toBe(true);
    expect(noticeContent(notice("n", "o1", { kind: "git_remote_command", command: "git push", files: [] }), "s1")).toMatchObject({
      detail: false,
      rowText: "git push",
    });
    expect(noticeContent(notice("n", "o1", { kind: "repository_unchecked", message: "boom", files: [] }), "s1").title).toBe(
      "Briareu could not check your repository after s1: boom",
    );
  });

  it("starts the remote command title with a capital for a phrase, and keeps a subtask ref as it is", () => {
    const remote = notice("n", "o1", { kind: "git_remote_command", command: "git push", files: [] });
    expect(noticeContent(remote, "the leader").title).toBe("The leader ran a git command that reaches beyond its folder");
    expect(noticeContent(remote, "a worker").title).toBe("A worker ran a git command that reaches beyond its folder");
    expect(noticeContent(remote, "s2").title).toBe("s2 ran a git command that reaches beyond its folder");
  });

  it("makes hidden characters visible in files, commands, refs and reasons", () => {
    const markers = notice("n", "o1", { files: ["src/a\u202Eb.ts"] });
    expect(noticeContent(markers, "s1").files).toEqual(["src/a<U+202E>b.ts"]);
    const remote = notice("n", "o1", { kind: "git_remote_command", command: "git push\u200B origin", files: [] });
    expect(noticeContent(remote, "s1").rowText).toBe("git push<U+200B> origin");
    const unchecked = notice("n", "o1", { kind: "repository_unchecked", message: "bad\u202E", files: [] });
    expect(noticeContent(unchecked, "s1").title).toBe("Briareu could not check your repository after s1: bad<U+202E>");
    expect(refChangeLine({ name: "refs/heads/ma\u202Ein", change: "created", from: null, to: "9e01b7a" })).toBe("New branch ma<U+202E>in");
    expect(headChangeLine({ from: "refs/heads/a", to: "refs/heads/b\u200B" })).toBe("HEAD now points at b<U+200B> (was a)");
  });

  it("makes hidden characters visible in conflict sentences", () => {
    const renamed = applyConflict("a.ts", { kind: "renamed_by_you", yours: { action: "renamed", to: "x\u202Ey.ts" } });
    expect(conflictSentence(renamed)).toContain("x<U+202E>y.ts");
    expect(agentsVersionAt("e71b5f0:a\u200B.ts")).toContain("a<U+200B>.ts");
  });

  it("titles the notification by kind, and generically before the kind is known", () => {
    expect(noticeNotificationTitle("conflict_markers")).toBe("Conflict markers to resolve");
    expect(noticeNotificationTitle("repository_changed")).toBe("Your repository changed");
    expect(noticeNotificationTitle(null)).toBe("Needs your attention");
  });
});
