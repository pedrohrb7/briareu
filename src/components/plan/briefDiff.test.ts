import { describe, expect, it } from "vitest";

import { briefSegments } from "./briefDiff";

const added = (text: string) => ({ text, added: true });
const same = (text: string) => ({ text, added: false });

describe("briefSegments", () => {
  it("returns the text as one piece when nothing changed", () => {
    expect(briefSegments("Add a button.", "Add a button.")).toEqual([same("Add a button.")]);
  });

  it("marks a sentence added at the end, as the replan prototype draws it", () => {
    const before = "Add a button. Disable it while it loads.";
    const after = `${before} Hide it below 640 px wide.`;
    expect(briefSegments(before, after)).toEqual([same(`${before} `), added("Hide it below 640 px wide.")]);
  });

  it("marks words inserted in the middle and keeps the rest", () => {
    expect(briefSegments("Reuse SalesQuery for filters", "Reuse the SalesQuery type for the filters")).toEqual([
      same("Reuse "),
      added("the"),
      same(" SalesQuery "),
      added("type"),
      same(" for "),
      added("the"),
      same(" filters"),
    ]);
  });

  it("marks a replaced word and does not show the removed one", () => {
    const pieces = briefSegments("use the old endpoint now", "use the new endpoint now");
    expect(pieces.map((piece) => piece.text).join("")).toBe("use the new endpoint now");
    expect(pieces.filter((piece) => piece.added).map((piece) => piece.text)).toEqual(["new"]);
  });

  it("marks everything when the old brief was empty", () => {
    expect(briefSegments("", "A brand new brief")).toEqual([added("A brand new brief")]);
  });

  it("returns nothing for an empty new brief", () => {
    expect(briefSegments("something", "")).toEqual([]);
  });

  it("marks the whole middle of a very long text instead of comparing it", () => {
    const words = (prefix: string): string => Array.from({ length: 2500 }, (_, index) => `${prefix}${String(index)}`).join(" ");
    const pieces = briefSegments(`start ${words("a")} end`, `start ${words("b")} end`);
    expect(pieces[0]).toEqual(same("start "));
    expect(pieces.at(-1)).toEqual(same(" end"));
    expect(pieces[1]?.added).toBe(true);
  });
});
