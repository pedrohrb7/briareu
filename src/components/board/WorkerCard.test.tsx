import { act, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { WorkerView } from "../../bindings/WorkerView";
import { worker } from "../../test/fixtures";
import { renderWithStore } from "../../test/render";
import { WorkerCard } from "./WorkerCard";

const usage = { input: 1234, output: 56, cache_read: 0, cache_write: 0 };

function card(overrides: Partial<WorkerView> = {}, selected = false, onToggle = vi.fn()) {
  const view = worker("w1", "o1", {
    title: "Add paging to /users",
    model: "claude-haiku-5-5",
    started_at: 1_000_000,
    ...overrides,
  });
  const result = renderWithStore(<WorkerCard worker={view} selected={selected} onToggle={onToggle} />);
  return { ...result, onToggle, button: within(result.container).getByRole("button") };
}

describe("WorkerCard", () => {
  it("shows every field of rule 12 for a finished worker, with no estimate marks", () => {
    const { button } = card({
      state: "succeeded",
      started_at: 1_000_000,
      ended_at: 1_065_000,
      usage,
      usage_final: true,
      cost_usd: 0.0123,
      cost_final: true,
      last_step: { kind: "command", command: "npm test" },
    });

    const inside = within(button);
    expect(inside.getByText("Add paging to /users")).toBeInTheDocument(); // title
    expect(inside.getByText("Succeeded")).toBeInTheDocument(); // state
    expect(inside.getByText("Claude Code")).toBeInTheDocument(); // provider
    expect(inside.getByText("claude-haiku-5-5")).toBeInTheDocument(); // model
    expect(inside.getByText(/1m 05s/)).toBeInTheDocument(); // elapsed
    expect(inside.getByText("in 1.2K / out 56")).toBeInTheDocument(); // tokens
    expect(inside.getByText("$0.0123")).toBeInTheDocument(); // cost
    expect(inside.getByText("$ npm test")).toBeInTheDocument(); // last step
    expect(button).not.toHaveTextContent("est.");
  });

  it("marks tokens and cost as estimates until the provider's final numbers arrive (rule 13)", () => {
    const { button } = card({ state: "running", usage, usage_final: false, cost_usd: 0.0123, cost_final: false });
    expect(within(button).getByText("in 1.2K / out 56 (est.)")).toBeInTheDocument();
    expect(within(button).getByText("$0.0123 (est.)")).toBeInTheDocument();
  });

  it("names the card by its title and state, says whether its panel is open, and reports clicks", async () => {
    const { button, onToggle, user } = card({ state: "running" }, true);
    expect(button).toHaveAccessibleName("Add paging to /users, Running");
    expect(button).toHaveAttribute("aria-pressed", "true");
    expect(button).toHaveAccessibleDescription(/Elapsed/);

    await user.click(button);
    expect(onToggle).toHaveBeenCalledWith("w1");
  });

  it("counts the denials with a plural form (rule 20)", () => {
    expect(within(card({ denials: [] }).button).queryByText(/denial/)).toBeNull();
    const denial = { call_id: null, tool: "Bash", summary: "npm test", input: {} };
    expect(within(card({ denials: [denial] }).button).getByText("1 denial")).toBeInTheDocument();
    expect(within(card({ denials: [denial, denial] }).button).getByText("2 denials")).toBeInTheDocument();
  });

  it("warns on a bypass-permissions worker (rule 9)", () => {
    expect(within(card({ bypass_permissions: true }).button).getByText("Bypass permissions")).toBeInTheDocument();
    expect(within(card({ bypass_permissions: false }).button).queryByText("Bypass permissions")).toBeNull();
  });

  it("says why a failed worker failed, in words", () => {
    const { button } = card({ state: "failed", failure: { reason: "cli_not_found", message: "no such file" } });
    expect(within(button).getByText("Claude Code was not found on this computer.")).toBeInTheDocument();
  });

  it("says an interrupted worker was cut off by the app closing (rule 19)", () => {
    const { button } = card({ state: "interrupted", ended_at: null });
    expect(within(button).getByText("The app closed before this worker finished.")).toBeInTheDocument();
  });

  it("says a worker cancelled while queued never started", () => {
    const { button } = card({ state: "cancelled", started_at: null, ended_at: 1_000_006 });
    expect(within(button).getByText("Cancelled before it started.")).toBeInTheDocument();
    expect(within(button).queryByText("No usage reported")).not.toBeInTheDocument();
  });

  it("says a worker interrupted while queued never started", () => {
    const { button } = card({ state: "interrupted", started_at: null, ended_at: null });
    expect(within(button).getByText("The app closed before this worker started.")).toBeInTheDocument();
    expect(within(button).queryByText("No usage reported")).not.toBeInTheDocument();
  });

  it("shows a queued worker as waiting, and a worker with no usage reported as such", () => {
    expect(within(card({ state: "queued", started_at: null }).button).getByText("Waiting for a free slot.")).toBeInTheDocument();
    const { button } = card({ state: "failed", ended_at: 1_000_006, failure: { reason: "exit_nonzero", message: null } });
    expect(within(button).getByText("No usage reported")).toBeInTheDocument();
  });

  it("shows the default model when none is set, and the wait for a first step while it runs", () => {
    const { button } = card({ state: "running", model: null, last_step: null });
    expect(within(button).getByText("Default model")).toBeInTheDocument();
    expect(within(button).getByText("Waiting for the first step...")).toBeInTheDocument();
  });

  it("cuts a long last step to one line and keeps the full text in the tooltip", () => {
    const { button } = card({ state: "running", last_step: { kind: "message", text: "a".repeat(300) } });
    const step = within(button).getByText(/^said: a+\.\.\.$/);
    expect(step).toHaveAttribute("title", step.textContent);
    expect(step.textContent.length).toBeLessThan(120);
  });
});

describe("WorkerCard elapsed time", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(1_010_000);
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("ticks for an active worker through the shared clock, and not for a finished one", () => {
    const running = worker("w1", "o1", { state: "running", started_at: 1_000_000 });
    const done = worker("w2", "o1", { state: "succeeded", started_at: 1_000_000, ended_at: 1_005_000 });
    renderWithStore(
      <>
        <WorkerCard worker={running} selected={false} onToggle={vi.fn()} />
        <WorkerCard worker={done} selected={false} onToggle={vi.fn()} />
      </>,
    );
    const [first, second] = screen.getAllByRole("button");
    expect(first).toHaveTextContent("10.0s");
    expect(second).toHaveTextContent("5.0s");

    act(() => {
      vi.advanceTimersByTime(3000);
    });
    expect(first).toHaveTextContent("13.0s");
    expect(second).toHaveTextContent("5.0s");
  });

  it("runs no timer when only finished workers are on screen", () => {
    const done = worker("w2", "o1", { state: "succeeded", started_at: 1_000_000, ended_at: 1_005_000 });
    const { store, unmount } = renderWithStore(<WorkerCard worker={done} selected={false} onToggle={vi.fn()} />);
    const before = vi.getTimerCount();
    const stop = store.clock.subscribe(() => undefined);
    expect(vi.getTimerCount()).toBe(before + 1); // the clock was idle: only our subscription started it
    stop();
    unmount();
  });

  it("stops ticking when the card unmounts", () => {
    const running = worker("w1", "o1", { state: "running", started_at: 1_000_000 });
    const { store, unmount } = renderWithStore(<WorkerCard worker={running} selected={false} onToggle={vi.fn()} />);
    const during = vi.getTimerCount();
    unmount();
    expect(vi.getTimerCount()).toBeLessThan(during);
    expect(store.clock.getNow()).toBeGreaterThan(0);
  });
});
