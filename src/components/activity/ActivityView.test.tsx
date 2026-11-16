import { screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { emptyDetail } from "../../lib/appState";
import { applyView, entryWith, firstCommitBrief, leaderMessage, planSubtask, planVersion, question, summary } from "../../test/fixtures";
import { renderWithStore } from "../../test/render";
import { ActivityView } from "./ActivityView";

const base = summary("o1", { mode: "leader", stage: "running", goal: "Add a CSV export", created_at: 1_000 });

function show(overrides: Partial<Parameters<typeof ActivityView>[0]> = {}, detail = emptyDetail("ready")) {
  const onRetry = vi.fn();
  const ui = renderWithStore(
    <ActivityView summary={base} detail={detail} workers={[]} leaderEntries={[]} loading={false} error={null} onRetry={onRetry} {...overrides} />,
  );
  return { ...ui, onRetry };
}

const turn = (seq: number, tool: string, target: string) =>
  entryWith(seq, { source: "agent", event: { kind: "tool_call", call_id: `t${String(seq)}`, tool, input: { file_path: target } } }, { ts: 2_000 + seq }, "lw");

describe("ActivityView", () => {
  it("is a region named for its order, and starts with what the user started", () => {
    show();
    const timeline = screen.getByRole("region", { name: "Activity, newest first" });
    expect(timeline).toHaveTextContent("started the orchestration");
    expect(timeline).toHaveTextContent("Add a CSV export");
  });

  it("filters the timeline, with the current filter pressed", async () => {
    const detail = { ...emptyDetail("ready"), plans: [planVersion("o1", 1, [planSubtask("s1")])], leaderMessages: [leaderMessage("o1", 1, { text: "Use SalesQuery" })] };
    const { user } = show({}, detail);
    expect(screen.getByRole("button", { name: "All" })).toHaveAttribute("aria-pressed", "true");

    await user.click(screen.getByRole("button", { name: "Messages" }));
    const timeline = screen.getByRole("region", { name: "Activity, newest first" });
    expect(timeline).toHaveTextContent("Use SalesQuery");
    expect(timeline).not.toHaveTextContent("proposed plan v1");
    expect(screen.getByRole("button", { name: "Messages" })).toHaveAttribute("aria-pressed", "true");

    await user.click(screen.getByRole("button", { name: "Plans" }));
    expect(timeline).toHaveTextContent("proposed plan v1");
  });

  it("hides the tool calls with the switch, and shows them again", async () => {
    const { user } = show({ leaderEntries: [turn(1, "Read", "src/a.ts"), turn(2, "Grep", "src/b.ts")] });
    expect(screen.getByText("read src/a.ts")).toBeInTheDocument();

    await user.click(screen.getByRole("switch", { name: "Tool calls" }));
    expect(screen.queryByText("read src/a.ts")).toBeNull();
    expect(screen.getByRole("switch", { name: "Tool calls" })).not.toBeChecked();

    await user.click(screen.getByRole("switch", { name: "Tool calls" }));
    expect(screen.getByText("read src/a.ts")).toBeInTheDocument();
  });

  it("draws an open question for the user as a card, with the suggestion and how long it waits", () => {
    const detail = { ...emptyDetail("ready"), questions: [question("o1", "q1", { question: "Archived too?", suggestion: "Follow the filters", created_at: Date.now() - 4 * 60_000 })] };
    show({}, detail);
    const timeline = screen.getByRole("region", { name: "Activity, newest first" });
    expect(timeline).toHaveTextContent("The leader asked you");
    expect(timeline).toHaveTextContent("waiting 4 min");
    expect(timeline).toHaveTextContent("Suggests: Follow the filters");
  });

  it("shows a message with its delivery state", () => {
    const detail = { ...emptyDetail("ready"), leaderMessages: [leaderMessage("o1", 1, { text: "Hello", delivered_at: 10, settled_at: 11 })] };
    show({}, detail);
    expect(screen.getByText(/^read \d\d:\d\d$/)).toBeInTheDocument();
  });

  it("shows older activity on request, newest first", async () => {
    const messages = Array.from({ length: 160 }, (_, index) => leaderMessage("o1", index + 1, { text: `message ${String(index + 1)}`, created_at: 10_000 + index }));
    const { user } = show({}, { ...emptyDetail("ready"), leaderMessages: messages });
    const timeline = screen.getByRole("region", { name: "Activity, newest first" });
    expect(within(timeline).getByText("message 160")).toBeInTheDocument();
    expect(within(timeline).queryByText("message 1")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Show older activity" }));
    expect(within(timeline).getByText("message 1")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Show older activity" })).toBeNull();
  });

  it("says the leader's log is loading, and why and how to retry when it failed", async () => {
    const { unmount } = show({ loading: true });
    expect(screen.getByRole("status")).toHaveTextContent("Loading the leader's log...");
    expect(screen.getByRole("region", { name: "Activity, newest first" })).toHaveAttribute("aria-busy", "true");
    unmount();

    const { user, onRetry } = show({ error: "database is locked" });
    expect(screen.getByRole("alert")).toHaveTextContent("Could not load the leader's log. database is locked");
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });

  it("says when a filter has nothing to show", async () => {
    const { user } = show();
    await user.click(screen.getByRole("button", { name: "Checks" }));
    expect(screen.getByText("Nothing has happened yet.")).toBeInTheDocument();
  });
});

describe("ActivityView: Undo", () => {
  const detail = { ...emptyDetail("ready"), applies: [applyView("a1", "o1")] };

  it("shows the Undo link of the latest apply and undoes it", async () => {
    const onUndo = vi.fn();
    const { user } = show({ onUndo }, detail);
    await user.click(screen.getByRole("button", { name: "Undo" }));
    expect(onUndo).toHaveBeenCalledWith("a1");
  });

  it("shows no Undo link without a handler or when the apply cannot be undone", () => {
    show({}, detail);
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
    show({ onUndo: vi.fn() }, { ...emptyDetail("ready"), applies: [applyView("a1", "o1", { undoable: false })] });
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  });

  it("disables the link while an undo runs", () => {
    show({ onUndo: vi.fn(), undoing: "a1" }, detail);
    expect(screen.getByRole("button", { name: "Undo" })).toBeDisabled();
  });

  it("ends with the first commit line when Briareu made it, the hash and branch in monospace", () => {
    show({ summary: { ...base, first_commit: firstCommitBrief() } });
    const timeline = screen.getByRole("region", { name: "Activity, newest first" });
    expect(timeline).toHaveTextContent(/First commit\s*1a2b3c4 made at your request on main at \d\d:\d\d: 128 files/);
    expect(within(timeline).getByText("1a2b3c4")).toHaveClass("mono");
    expect(within(timeline).getByText("main")).toHaveClass("mono");
  });

  it("has no first commit line without first_commit", () => {
    show();
    expect(screen.getByRole("region", { name: "Activity, newest first" })).not.toHaveTextContent("First commit");
  });
});
