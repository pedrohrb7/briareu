import { describe, expect, it } from "vitest";

import { applyConflict, applyPreview, applyView } from "../../test/fixtures";
import {
  back,
  confirmationOf,
  confirmItems,
  conflictItems,
  failed,
  failureOf,
  firstToReview,
  groupsOf,
  loaded,
  previewItems,
  review,
  settled,
  started,
} from "./applyModel";

const kept = applyConflict("README.md", { kind: "deleted_by_you", resolution: "keep_yours", agent_version: "e71b5f0:README.md" });
const marked = applyConflict("src/a.ts");
const withConflicts = applyPreview({ conflicts: [kept, marked] });

describe("loaded", () => {
  it("opens the preview, or the conflicts when any file conflicts (rule 9)", () => {
    expect(loaded(applyPreview()).step).toBe("preview");
    expect(loaded(withConflicts).step).toBe("conflicts");
  });
});

describe("the confirmation step (rules 52 to 56)", () => {
  it("opens only from the conflicts and goes back to them without writing", () => {
    const conflicts = loaded(withConflicts);
    const confirming = review(conflicts);
    expect(confirming.step).toBe("confirm_markers");
    expect(back(confirming).step).toBe("conflicts");
    expect(review(loaded(applyPreview())).step).toBe("preview");
  });

  it("counts the two groups the way the core does", () => {
    expect(groupsOf(withConflicts.conflicts).withMarkers.map((c) => c.path)).toEqual(["src/a.ts"]);
    expect(groupsOf(withConflicts.conflicts).keepYours.map((c) => c.path)).toEqual(["README.md"]);
    expect(confirmationOf(withConflicts)).toEqual({ with_markers: 1, keep_yours: 1 });
  });

  it("sends no confirmation from the preview and the preview's counts from the step", () => {
    expect(started(loaded(applyPreview())).confirmation).toBeNull();
    const confirming = review(loaded(withConflicts));
    const run = started(confirming);
    expect(run.confirmation).toEqual({ with_markers: 1, keep_yours: 1 });
    expect(run.state.step).toBe("applying");
  });

  it("never applies from the conflicts state", () => {
    const conflicts = loaded(withConflicts);
    expect(started(conflicts).state).toBe(conflicts);
    expect(started(conflicts).confirmation).toBeNull();
  });

  it("opens the first file that gets markers, else the first that keeps yours", () => {
    expect(firstToReview(withConflicts)).toBe("src/a.ts");
    expect(firstToReview(applyPreview({ conflicts: [kept] }))).toBe("README.md");
    expect(firstToReview(applyPreview())).toBeNull();
  });

  it("lists the files of each group, with where the agents' version can be read", () => {
    const items = confirmItems(withConflicts, "Get conflict markers", "Keep your version");
    expect(items.map((item) => [item.path, item.group])).toEqual([
      ["src/a.ts", "Get conflict markers"],
      ["README.md", "Keep your version"],
    ]);
    expect(items[1]?.caption).toBe("Agents' version: e71b5f0:README.md");
  });
});

describe("settled", () => {
  const applying = started(loaded(applyPreview())).state;
  const confirming = started(review(loaded(withConflicts))).state;

  it("is done when the apply reached the folder", () => {
    const apply = applyView("a1", "o1");
    expect(settled(applying, { outcome: "applied", apply }, 9)).toEqual({ done: apply });
  });

  it("shows a changed preview with a banner naming the new branch", () => {
    const next = applyPreview({ folder_branch: "feature/x", token: "token-2" });
    const result = settled(applying, { outcome: "changed", preview: next }, 9);
    expect(result).toMatchObject({ state: { step: "preview", preview: next, banner: { kind: "changed", branch: "feature/x" } } });
  });

  it("leaves the branch out of the banner when only the files moved", () => {
    const result = settled(applying, { outcome: "changed", preview: applyPreview({ token: "token-2" }) }, 9);
    expect(result).toMatchObject({ state: { banner: { kind: "changed", branch: undefined } } });
  });

  it("voids the confirmation when the folder changed while confirming: the conflicts again, never an apply", () => {
    const next = applyPreview({ conflicts: [marked], token: "token-2" });
    const result = settled(confirming, { outcome: "changed", preview: next }, 9);
    expect(result).toMatchObject({ state: { step: "conflicts", preview: next, banner: { kind: "confirmation_void" } } });
  });

  it("goes to the conflicts when an apply without confirmation meets them", () => {
    const result = settled(applying, { outcome: "conflicts", preview: withConflicts }, 9);
    expect(result).toMatchObject({ state: { step: "conflicts", banner: null } });
  });
});

describe("failureOf", () => {
  it("reads the blocker, the failed apply and the expired preview from the error", () => {
    const base = { message: "m", fields: [] };
    expect(failureOf({ ...base, code: "apply_blocked", details: { kind: "apply_blocked", blocker: { kind: "nothing_to_apply" } } }).blocker).toEqual({
      kind: "nothing_to_apply",
    });
    const apply = applyView("a1", "o1", { state: "rolled_back" });
    expect(failureOf({ ...base, code: "apply_failed", details: { kind: "apply_failed", apply } }).failed).toBe(apply);
    expect(failureOf({ ...base, code: "preview_expired", details: null }).expired).toBe(true);
    expect(failed(failureOf({ ...base, code: "internal", details: null })).step).toBe("error");
  });
});

describe("the file lists", () => {
  it("groups the written files by kind and ends with what is already in the folder", () => {
    const preview = applyPreview({
      files: [
        { path: "b.ts", old_path: null, change: "modified", combined: true },
        { path: "a.ts", old_path: null, change: "added", combined: false },
        { path: "new.ts", old_path: "old.ts", change: "renamed", combined: false },
        { path: "gone.ts", old_path: null, change: "deleted", combined: false },
        { path: "x.sh", old_path: null, change: "mode_changed", combined: false },
      ],
      unchanged: ["same.ts"],
    });
    const items = previewItems(preview);
    expect(items.map((item) => [item.path, item.group])).toEqual([
      ["a.ts", "Added"],
      ["b.ts", "Changed"],
      ["x.sh", "Changed"],
      ["gone.ts", "Deleted"],
      ["new.ts", "Renamed"],
      ["same.ts", "Already in your folder"],
    ]);
    expect(items[1]?.caption).toBe("Combined with your edits");
    expect(items[4]?.oldPath).toBe("old.ts");
    expect(items[5]?.kind).toBe("unchanged");
  });

  it("says for each conflict what both sides did and what the markers mode does", () => {
    const items = conflictItems(withConflicts.conflicts, "Conflicting files");
    expect(items[0]?.caption).toContain("Keeps yours");
    expect(items[0]?.caption).toContain("You deleted it, and the agents changed it.");
    expect(items[1]?.caption).toContain("Markers");
    expect(items[1]?.caption).toContain("You and the agents changed the same lines.");
  });
});
