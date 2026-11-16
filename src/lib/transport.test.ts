import { describe, expect, it } from "vitest";

import { isApiError, toApiCallError } from "./transport";

const error = (code: string) => ({ code, message: "m", fields: [], details: null });

describe("isApiError", () => {
  it.each(["apply_blocked", "apply_failed", "git_timeout", "preview_expired", "bypass_unavailable"])(
    "knows the %s code of the apply feature",
    (code) => {
      expect(isApiError(error(code))).toBe(true);
      expect(toApiCallError(error(code)).error.code).toBe(code);
    },
  );

  it("does not take an unknown code for an ApiError", () => {
    expect(isApiError(error("weird"))).toBe(false);
    expect(toApiCallError(error("weird")).error.code).toBe("internal");
  });
});

describe("isApiError, first commit", () => {
  it.each(["first_commit_blocked", "first_commit_failed", "cancelled"])("knows the %s code", (code) => {
    expect(isApiError(error(code))).toBe(true);
    expect(toApiCallError(error(code)).error.code).toBe(code);
  });
});
