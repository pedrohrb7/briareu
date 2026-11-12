import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import { summary } from "../../test/fixtures";
import { detail, readyTransport, renderWithStore } from "../../test/render";
import { OrchestrationMenu } from "./OrchestrationMenu";

const counts = { queued: 0, starting: 0, running: 2, waiting: 0, succeeded: 1, failed: 0, cancelled: 0, interrupted: 0 };

function show(overrides: Partial<OrchestrationSummary> = {}, transport = readyTransport()) {
  const view = summary("o1", { mode: "leader", stage: "running", goal: "Add a CSV export to the sales report", worker_counts: counts, ...overrides });
  return renderWithStore(<OrchestrationMenu summary={view} />, transport);
}

describe("OrchestrationMenu", () => {
  it("asks before cancelling, in the words of dialogs.html", async () => {
    const { user } = show();
    await user.click(screen.getByRole("button", { name: "More" }));
    await user.click(screen.getByRole("menuitem", { name: "Cancel orchestration" }));
    const dialog = screen.getByRole("dialog", { name: 'Cancel "Add a CSV export to the sales report"?' });
    expect(dialog).toHaveTextContent("The leader and 2 workers stop. The branches and worktrees keep the work done so far.");
    expect(within(dialog).getByRole("button", { name: "Keep going" })).toHaveFocus();
    expect(within(dialog).getByRole("button", { name: "Cancel orchestration" })).toBeInTheDocument();
  });

  it("titles the dialog with the first line of a long multi-line goal", async () => {
    const { user } = show({ goal: "line one\nline two ".repeat(20) });
    await user.click(screen.getByRole("button", { name: "More" }));
    await user.click(screen.getByRole("menuitem", { name: "Cancel orchestration" }));
    expect(screen.getByRole("dialog", { name: 'Cancel "line one..."?' })).toBeInTheDocument();
  });

  it("cancels only when confirmed, with the id of the orchestration", async () => {
    const transport = readyTransport().on("cancel_orchestration", detail("o1"));
    const { user } = show({}, transport);
    await user.click(screen.getByRole("button", { name: "More" }));
    await user.click(screen.getByRole("menuitem", { name: "Cancel orchestration" }));
    await user.click(screen.getByRole("button", { name: "Keep going" }));
    expect(transport.callsTo("cancel_orchestration")).toHaveLength(0);

    await user.click(screen.getByRole("button", { name: "More" }));
    await user.click(screen.getByRole("menuitem", { name: "Cancel orchestration" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel orchestration" }));
    expect(transport.callsTo("cancel_orchestration")).toEqual([{ method: "cancel_orchestration", params: { orchestration_id: "o1" } }]);
    await expect.poll(() => screen.queryByRole("dialog")).toBeNull();
  });

  it("shows the reason in a toast when the core refuses", async () => {
    const transport = readyTransport().fail("cancel_orchestration", { code: "conflict", message: "already finished" });
    const { user } = show({}, transport);
    await user.click(screen.getByRole("button", { name: "More" }));
    await user.click(screen.getByRole("menuitem", { name: "Cancel orchestration" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel orchestration" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Could not cancel the orchestration.");
    expect(alert).toHaveTextContent("already finished");
  });

  it("makes cancelling unavailable once the orchestration is completed or cancelled", async () => {
    for (const stage of ["completed", "cancelled"] as const) {
      const { user, unmount } = show({ stage });
      await user.click(screen.getByRole("button", { name: "More" }));
      const item = screen.getByRole("menuitem", { name: "Cancel orchestration" });
      expect(item).toHaveAttribute("aria-disabled", "true");
      await user.click(item);
      expect(screen.queryByRole("dialog")).toBeNull();
      unmount();
    }
  });

  it("counts one worker and none in the sentence", async () => {
    const one = show({ worker_counts: { ...counts, running: 1 } });
    await one.user.click(screen.getByRole("button", { name: "More" }));
    await one.user.click(screen.getByRole("menuitem", { name: "Cancel orchestration" }));
    expect(screen.getByRole("dialog")).toHaveTextContent("The leader and 1 worker stop");
    one.unmount();
    const none = show({ worker_counts: { ...counts, running: 0 } });
    await none.user.click(screen.getByRole("button", { name: "More" }));
    await none.user.click(screen.getByRole("menuitem", { name: "Cancel orchestration" }));
    expect(screen.getByRole("dialog")).toHaveTextContent("The leader stops. The branches and worktrees keep the work done so far.");
  });
});
