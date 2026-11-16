import { describe, expect, it } from "vitest";

import { emptyPreview, fileEntry, firstCommitPreview, flaggedPreview, folderEntry, failure } from "../../test/firstCommitFixtures";
import {
  attempted,
  blurred,
  canConfirm,
  confirmed,
  edited,
  failedWith,
  flagsByPath,
  flattenTree,
  formatEntrySize,
  INITIAL,
  isEmptyCommit,
  needsTick,
  previewLoaded,
  reloading,
  ticked,
  visibleErrors,
  type ChildState,
} from "./firstCommitModel";

const loadedState = () => previewLoaded(INITIAL, firstCommitPreview(), false);

describe("previewLoaded", () => {
  it("fills the identity from git the first time", () => {
    const state = loadedState();
    expect(state.step).toBe("preview");
    expect(state.identity).toEqual({ name: "Sam Rivera", email: "sam@example.com" });
  });

  it("starts empty for the parts git does not have", () => {
    const state = previewLoaded(INITIAL, firstCommitPreview({ identity: { name: "Sam", email: null } }), false);
    expect(state.identity).toEqual({ name: "Sam", email: "" });
  });

  it("keeps what the user typed across previews and clears the tick", () => {
    let state = ticked(edited(loadedState(), "name", "Ada Lovelace"), true);
    state = previewLoaded(reloading(state), firstCommitPreview({ token: "preview-2", identity: { name: "Other", email: "o@x.y" } }), true);
    expect(state.identity?.name).toBe("Ada Lovelace");
    expect(state.checked).toBe(false);
    expect(state.changed).toBe(true);
    expect(state.preview?.token).toBe("preview-2");
  });

  it("keeps the identity through a failure and a new read", () => {
    const state = reloading(failedWith(edited(loadedState(), "email", "ada@example.com"), { kind: "failed", failure: failure() }));
    expect(state.step).toBe("loading");
    expect(state.identity?.email).toBe("ada@example.com");
    expect(state.problem).toBeNull();
  });
});

describe("the confirmation (rule 72)", () => {
  it("is on with a valid identity and nothing flagged", () => {
    expect(canConfirm(loadedState())).toBe(true);
  });

  it("is off while a field is invalid", () => {
    expect(canConfirm(edited(loadedState(), "email", "not an email"))).toBe(false);
    expect(canConfirm(edited(loadedState(), "name", "  "))).toBe(false);
  });

  it("needs the tick when anything is flagged, and not otherwise", () => {
    const flagged = previewLoaded(INITIAL, flaggedPreview(), false);
    expect(needsTick(flaggedPreview())).toBe(true);
    expect(needsTick(firstCommitPreview())).toBe(false);
    expect(canConfirm(flagged)).toBe(false);
    expect(canConfirm(ticked(flagged, true))).toBe(true);
    expect(canConfirm(ticked(ticked(flagged, true), false))).toBe(false);
  });

  it("is off outside the preview step", () => {
    expect(canConfirm(INITIAL)).toBe(false);
    expect(canConfirm({ ...loadedState(), step: "committing" })).toBe(false);
  });

  it("sends the trimmed identity, the token and what the tick said", () => {
    const state = ticked(edited(edited(previewLoaded(INITIAL, flaggedPreview(), false), "name", "  Ada  "), "email", " ada@example.com "), true);
    const next = confirmed(state, "/work/new");
    expect(next?.state.step).toBe("committing");
    expect(next?.params).toEqual({ folder: "/work/new", token: "preview-1", name: "Ada", email: "ada@example.com", files_checked: true });
  });

  it("does not confirm what is not allowed", () => {
    expect(confirmed(previewLoaded(INITIAL, flaggedPreview(), false), "/work/new")).toBeNull();
  });
});

describe("when an identity error shows", () => {
  it("not before the field loses focus", () => {
    const state = edited(loadedState(), "email", "");
    expect(visibleErrors(state)).toEqual({ name: null, email: null });
    expect(visibleErrors(blurred(state, "email"))).toEqual({ name: null, email: "empty" });
  });

  it("every error shows after an attempt", () => {
    const state = attempted(edited(edited(loadedState(), "email", "a b"), "name", ""));
    expect(visibleErrors(state)).toEqual({ name: "empty", email: "space" });
  });
});

describe("formatEntrySize", () => {
  it.each([
    [0, "0 B"],
    [38, "38 B"],
    [214, "214 B"],
    [1126, "1.1 KB"],
    [3277, "3.2 KB"],
    [397_312, "388 KB"],
    [4_404_019, "4.2 MB"],
    [1_288_490_189, "1.2 GB"],
    [1_048_575, "1.0 MB"],
    [52_428_799, "50 MB"],
    [52_428_800, "50 MiB"],
    [75_497_472, "72 MiB"],
    [1_069_547_520, "1,020 MiB"],
    [1_073_741_824, "1.0 GB"],
  ])("%d is %s", (bytes, text) => {
    expect(formatEntrySize(bytes)).toBe(text);
  });

  it("writes the large-file line in MiB", () => {
    expect(formatEntrySize(75_497_472, true)).toBe("72 MiB");
  });
});

describe("flattenTree", () => {
  const top = [folderEntry("src", 2, 30), fileEntry("README.md", 5)];
  const children = new Map<string, ChildState>([
    ["src", { status: "loaded", entries: [folderEntry("src/lib", 1, 10), fileEntry("src/index.ts", 20)] }],
  ]);

  it("lists the top level when nothing is expanded", () => {
    const rows = flattenTree(top, new Set(), children);
    expect(rows.map((row) => row.key)).toEqual(["src", "README.md"]);
    expect(rows[0]).toMatchObject({ level: 0, expanded: false, position: 1, siblings: 2 });
    expect(rows[1]).toMatchObject({ expanded: null });
  });

  it("puts an expanded folder's children under it", () => {
    const rows = flattenTree(top, new Set(["src"]), children);
    expect(rows.map((row) => row.key)).toEqual(["src", "src/lib", "src/index.ts", "README.md"]);
    expect(rows[1]).toMatchObject({ level: 1, parent: "src", position: 1, siblings: 2, expanded: false });
  });

  it("shows a status row while a folder loads or when it cannot", () => {
    const loading = flattenTree(top, new Set(["src"]), new Map());
    expect(loading[1]).toMatchObject({ kind: "status", status: "loading", parent: "src", level: 1 });
    const expired = flattenTree(top, new Set(["src"]), new Map([["src", { status: "expired" } as const]]));
    expect(expired[1]).toMatchObject({ kind: "status", status: "expired" });
  });

  it("never expands a file", () => {
    const rows = flattenTree(top, new Set(["README.md"]), children);
    expect(rows.map((row) => row.key)).toEqual(["src", "README.md"]);
  });
});

describe("flagsByPath", () => {
  it("maps paths and leaves the large-commit line out", () => {
    const map = flagsByPath(flaggedPreview().flagged);
    expect(map.get(".env")).toBe("secret");
    expect(map.get("node_modules")).toBe("build_output");
    expect(map.get("backup")).toBeUndefined();
    expect(map.size).toBe(3);
  });
});

describe("isEmptyCommit", () => {
  it("is true when no file would be committed, whether the folder is empty or everything is ignored", () => {
    expect(isEmptyCommit(emptyPreview(true))).toBe(true);
    expect(isEmptyCommit(emptyPreview(false))).toBe(true);
  });

  it("is false for a folder with files, and does not follow folder_empty", () => {
    expect(isEmptyCommit(firstCommitPreview())).toBe(false);
    expect(isEmptyCommit(firstCommitPreview({ folder_empty: true }))).toBe(false);
  });
});
