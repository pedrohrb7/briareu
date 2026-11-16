import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { applyView } from "../../test/fixtures";
import { UndoResult } from "./UndoResult";

describe("UndoResult", () => {
  it("draws a bidirectional control in a left-behind path as a placeholder, in the text and the title", () => {
    const apply = applyView("a1", "o1", {
      state: "undone",
      undo: { restored: [], left: [{ path: "src/evil‮gnp.ts", reason: "changed_after" }] },
    });
    render(<UndoResult apply={apply} onClose={() => undefined} />);
    const path = screen.getByText("src/evil<U+202E>gnp.ts");
    expect(path).toHaveAttribute("title", "src/evil<U+202E>gnp.ts");
    expect(document.body.textContent).not.toContain("‮");
  });
});
