import { describe, expect, it } from "vitest";

import type { ApiError } from "../../bindings/ApiError";
import type { FirstCommitOffer } from "../../bindings/FirstCommitOffer";
import { andMore, configUnsupported, describeError, describeRefusal, firstCommitMade, sandboxReason } from "./messages";

describe("wording", () => {
  it("puts the field in front of the core's message and numbers subtasks from 1", () => {
    expect(describeError("goal", "must not be empty")).toBe("Goal must not be empty");
    expect(describeError("goal", "must not be empty", "manual")).toBe("Name must not be empty");
    expect(describeError("concurrency", "must be between 1 and 8")).toBe("Parallel must be between 1 and 8");
    expect(describeError("leader.model", "contains a control character")).toBe("Model contains a control character");
    expect(describeError("tasks[1].title", "is the same as the title of tasks[0]; titles must be unique")).toBe(
      "Title is the same as the title of subtask 1; titles must be unique",
    );
    expect(describeError("tasks", "needs at least one task")).toBe("Add at least one subtask.");
    expect(describeError("allowed_commands[0]", "is listed more than once")).toBe("Command is listed more than once");
    expect(describeError("leader_config", "is not supported")).toBe("Agent configuration is not supported");
    expect(describeError("workers_config", "is not supported", "manual")).toBe("Agent configuration is not supported");
  });

  it("explains each repository refusal", () => {
    const error = { fields: [], details: null, message: "m" };
    expect(describeRefusal({ ...error, code: "repo_not_found" })).toEqual({ kind: "error", text: "This folder does not exist." });
    expect(describeRefusal({ ...error, code: "repo_not_git" })).toEqual({ kind: "error", text: "This folder is not a git repository." });
    expect(describeRefusal({ ...error, code: "repo_bare" }).text).toMatch(/bare/);
    expect(describeRefusal({ ...error, code: "repo_no_commits" })).toEqual({ kind: "error", text: "This repository has no commits yet." });
    expect(describeRefusal({ ...error, code: "git_unavailable" }).text).toMatch(/Install git/);
    expect(describeRefusal({ ...error, code: "internal", message: "disk full" }).text).toMatch(/disk full/);
  });

  it("words the offer of rules 58 and 59", () => {
    const refused = (code: "repo_not_git" | "repo_no_commits", offer: FirstCommitOffer): ApiError => ({
      code,
      message: "m",
      fields: [],
      details: { kind: "first_commit_offer", offer },
    });
    const offered = { kind: "offered", folder: "/work/app", init: true } as const;
    expect(describeRefusal(refused("repo_not_git", offered))).toEqual({
      kind: "state",
      text: "This folder is not a git repository yet.",
      root: null,
      offer: { folder: "/work/app" },
    });
    expect(describeRefusal(refused("repo_no_commits", { ...offered, init: false }))).toMatchObject({
      kind: "state",
      text: "This repository has no commits yet.",
      offer: { folder: "/work/app" },
    });
    expect(describeRefusal(refused("repo_no_commits", { kind: "inside_repository", root: "/work/old" }))).toEqual({
      kind: "state",
      text: "This folder is inside the git repository at {root}, which has no commits yet. Choose that folder to make its first commit.",
      root: "/work/old",
      offer: null,
    });
    for (const reason of ["home", "filesystem_root", "drive_root"] as const) {
      expect(describeRefusal(refused("repo_not_git", { kind: "protected_folder", reason }))).toEqual({
        kind: "state",
        text: "Briareu does not make a repository of this folder. Choose your project's folder.",
        root: null,
        offer: null,
      });
    }
  });

  it("words the toast after the first commit, with plural forms", () => {
    expect(firstCommitMade("main", "1a2b3c4", 128)).toBe("First commit made on main: 1a2b3c4, 128 files");
    expect(firstCommitMade("main", "1a2b3c4", 1)).toBe("First commit made on main: 1a2b3c4, 1 file");
    expect(firstCommitMade("main", "1a2b3c4", 0)).toBe("First commit made on main: 1a2b3c4, 0 files");
    expect(firstCommitMade("main", "1a2b3c4", 1234)).toBe("First commit made on main: 1a2b3c4, 1,234 files");
  });

  it("says why skip-prompts is unavailable, and what to do", () => {
    expect(sandboxReason({ kind: "available" })).toBeNull();
    expect(sandboxReason({ kind: "unsupported_platform" })).toEqual({ reason: "Not available on Windows", advice: null });
    expect(sandboxReason({ kind: "missing", packages: ["bwrap", "socat"] })).toEqual({
      reason: "Needs bubblewrap and socat",
      advice: "Linux only. Install both, then open this form again.",
    });
    expect(sandboxReason({ kind: "missing", packages: ["socat"] })?.advice).toBe("Linux only. Install socat, then open this form again.");
    expect(sandboxReason({ kind: "missing", packages: ["bwrap"] })?.advice).toBe(
      "Linux only. Install bubblewrap, then open this form again.",
    );
  });
});

describe("agent configuration wording", () => {
  it("names the CLI that cannot load the user's configuration, in one sentence", () => {
    expect(configUnsupported("Codex")).toBe("Codex cannot load your configuration yet, so this role runs isolated.");
  });

  it("counts the names beyond a list with the number formatted", () => {
    expect(andMore(3)).toBe("and 3 more");
    expect(andMore(1200)).toBe("and 1,200 more");
  });
});
