import { describe, expect, it } from "vitest";

import type { ApiError } from "../bindings/ApiError";
import {
  blockerOf,
  checkEmail,
  checkName,
  failureOf,
  identityErrors,
  identityValid,
  offerOf,
  trimmedIdentity,
} from "./firstCommit";

const error = (details: ApiError["details"], code: ApiError["code"] = "repo_not_git"): ApiError => ({
  code,
  message: "m",
  fields: [],
  details,
});

describe("checkName", () => {
  it.each([
    ["Ada Lovelace", null],
    ["  Ada  ", null],
    ["Ana María Núñez", null],
    ["", "empty"],
    ["   ", "empty"],
    ["\t\n", "empty"],
    ["Ada\nLovelace", "control"],
    ["Ada\rLovelace", "control"],
    ["Ada\u0000", "control"],
    ["Ada\u0085Lovelace", "control"],
    ["Ada <ada>", "angle_bracket"],
    ["Ada>", "angle_bracket"],
  ])("%j gives %s", (value, expected) => {
    expect(checkName(value)).toBe(expected);
  });
});

describe("checkEmail", () => {
  it.each([
    ["ada@example.com", null],
    ["  ada@example.com  ", null],
    ["", "empty"],
    [" ", "empty"],
    ["ada@exa mple.com", "space"],
    ["ada @example.com", "space"],
    ["ada@example.com\n", null],
    ["ada@exam\nple.com", "control"],
    ["ada@example.com\u0007", "control"],
    ["<ada@example.com>", "angle_bracket"],
  ])("%j gives %s", (value, expected) => {
    expect(checkEmail(value)).toBe(expected);
  });
});

describe("identity", () => {
  it("reports both fields and is valid only when both pass", () => {
    expect(identityErrors({ name: "", email: "a b" })).toEqual({ name: "empty", email: "space" });
    expect(identityValid({ name: "Ada", email: "ada@example.com" })).toBe(true);
    expect(identityValid({ name: "Ada", email: "" })).toBe(false);
  });

  it("sends the trimmed values", () => {
    expect(trimmedIdentity({ name: " Ada ", email: "\tada@example.com\n" })).toEqual({
      name: "Ada",
      email: "ada@example.com",
    });
  });
});

describe("offerOf", () => {
  it("returns the offer of a refusal", () => {
    const offer = { kind: "offered", folder: "/work/new", init: true } as const;
    expect(offerOf(error({ kind: "first_commit_offer", offer }))).toEqual(offer);
    expect(offerOf(error({ kind: "first_commit_offer", offer }, "repo_no_commits"))).toEqual(offer);
  });

  it("returns the refusals that are not offered", () => {
    const inside = { kind: "inside_repository", root: "/work" } as const;
    const protectedFolder = { kind: "protected_folder", reason: "home" } as const;
    expect(offerOf(error({ kind: "first_commit_offer", offer: inside }))).toEqual(inside);
    expect(offerOf(error({ kind: "first_commit_offer", offer: protectedFolder }))).toEqual(protectedFolder);
  });

  it("is null without an offer", () => {
    expect(offerOf(error(null))).toBeNull();
    expect(offerOf(error({ kind: "dirty_tree", dirty_count: 1, dirty_paths: ["a"] }))).toBeNull();
  });
});

describe("blockerOf and failureOf", () => {
  it("read their own details only", () => {
    const blocker = { kind: "has_commits" } as const;
    const failure = { stage: "commit", message: "m", output: "o", initialized: true } as const;
    const blocked = error({ kind: "first_commit_blocked", blocker }, "first_commit_blocked");
    const failed = error({ kind: "first_commit_failed", failure }, "first_commit_failed");
    expect(blockerOf(blocked)).toEqual(blocker);
    expect(failureOf(failed)).toEqual(failure);
    expect(blockerOf(failed)).toBeNull();
    expect(failureOf(blocked)).toBeNull();
    expect(failureOf(error(null))).toBeNull();
  });
});
