import { describe, expect, it } from "vitest";

import { oneLine } from "../../lib/format";
import { cancelOrchestrationTitle } from "./messages";

describe("cancelOrchestrationTitle", () => {
  it("keeps a short goal whole", () => {
    expect(cancelOrchestrationTitle("Add a CSV export to the sales report")).toBe('Cancel "Add a CSV export to the sales report"?');
  });

  it("names only the first line of a multi-line goal", () => {
    const title = cancelOrchestrationTitle("Refactor the exporter\nKeep the public API\nAdd tests");
    expect(title).not.toContain("\n");
    expect(title).toBe('Cancel "Refactor the exporter..."?');
  });

  it("cuts a 300-character goal at 48 characters", () => {
    const goal = "x".repeat(300);
    const title = cancelOrchestrationTitle(goal);
    expect(title).toBe(`Cancel "${oneLine(goal, 48)}"?`);
    expect(title).toBe(`Cancel "${"x".repeat(48)}..."?`);
    expect(title.length).toBeLessThan(80);
  });
});
