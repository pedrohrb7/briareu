import { act, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { WorkerView } from "../../bindings/WorkerView";
import { worker } from "../../test/fixtures";
import { renderWithStore } from "../../test/render";
import { BoardCard } from "./BoardCard";
import { workerCard } from "./cardModel";

function card(overrides: Partial<WorkerView> = {}, selected = false, onToggle = vi.fn()) {
  const view = worker("w1", "o1", { title: "Add paging to /users", model: "claude-haiku-5-5", started_at: 1_000_000, position: 0, ...overrides });
  const result = renderWithStore(<BoardCard card={workerCard(view, 2, [])} selected={selected} onToggle={onToggle} />);
  return { ...result, onToggle, button: within(result.container).getByRole("button") };
}

describe("BoardCard", () => {
  it("shows only what the prototype draws: title, ref, model, time, cost and the state words or the last step", () => {
    const { button } = card({
      state: "succeeded",
      ended_at: 1_065_000,
      usage: { input: 1234, output: 56, cache_read: 0, cache_write: 0 },
      usage_final: true,
      cost_usd: 0.38,
      cost_final: true,
      last_step: { kind: "command", command: "npm test" },
    });
    const inside = within(button);
    expect(inside.getByText("Add paging to /users")).toBeInTheDocument();
    expect(inside.getByText("m1")).toBeInTheDocument();
    expect(inside.getByText("haiku")).toBeInTheDocument();
    expect(inside.getByText(/1m 05s/)).toBeInTheDocument();
    expect(inside.getByText("$0.38")).toBeInTheDocument();
    expect(inside.getByText("finished")).toBeInTheDocument();
    expect(inside.getByText("not merged")).toBeInTheDocument();
    // Provider, tokens and the rest are in the inspector.
    expect(button).not.toHaveTextContent(/Claude Code|tokens|in 1|out 56|est\./);
  });

  it("draws an estimated cost plain, with a tooltip that says it is an estimate (rule 13)", () => {
    const { button } = card({ state: "running", cost_usd: 0.03, cost_final: false });
    expect(button).toHaveTextContent("$0.03");
    expect(button).not.toHaveTextContent("est.");
    expect(within(button).getByTitle(/estimate/)).toHaveTextContent("$0.03");
    expect(within(card({ state: "succeeded", ended_at: 1_001_000, cost_usd: 0.03, cost_final: true }).button).queryByTitle(/estimate/)).toBeNull();
  });

  it("gives an interrupted worker, which never ended, a dash for its time", () => {
    const { button } = card({ state: "interrupted", ended_at: null, cost_usd: 0.02 });
    expect(within(button).getByText("-")).toBeInTheDocument();
    expect(button).not.toHaveTextContent("0s");
  });

  it("names the card by its ref, title and words, says whether its inspector is open, and reports clicks", async () => {
    const { button, onToggle, user } = card({ state: "running" }, true);
    expect(button).toHaveAccessibleName("m1 Add paging to /users, running");
    expect(button).toHaveAttribute("aria-pressed", "true");
    await user.click(button);
    expect(onToggle).toHaveBeenCalledWith("w1");
  });

  it("shows a queued card with its model only, and quieter than the others", () => {
    const { button } = card({ state: "queued", started_at: null });
    expect(button).toHaveTextContent("queued, 2 at a time");
    expect(button).toHaveTextContent("haiku");
    expect(button).not.toHaveTextContent("claude-haiku-5-5"); // the family, as board.html writes it
    expect(button).not.toHaveTextContent("$");
  });

  it("has no meta line at all when it has not started and has no model", () => {
    const { button } = card({ state: "queued", started_at: null, model: null });
    expect(within(button).getAllByText(/./).map((node) => node.textContent)).toEqual(["Add paging to /users", "m1", "queued, 2 at a time"]);
  });

  it("shows the denial as the state words, in warning", () => {
    const denial = { call_id: null, tool: "Bash", summary: "npm test", input: {} };
    expect(card({ denials: [denial] }).button).toHaveTextContent("denied a command");
    expect(card({ denials: [denial, denial] }).button).toHaveTextContent("denied 2 commands");
  });

  it("warns on a bypass-permissions worker, on every card (rule 9)", () => {
    expect(card({ bypass_permissions: true }).button).toHaveTextContent("Bypass permissions");
    expect(card({ bypass_permissions: false }).button).not.toHaveTextContent("Bypass permissions");
  });

  it("leaves the model out when none is set, and shows one line of what the agent said while it runs", () => {
    const { button } = card({ state: "running", model: null, last_step: { kind: "message", text: "a".repeat(300) } });
    expect(button).not.toHaveTextContent("Default model");
    const step = within(button).getByText(/^a+\.\.\.$/);
    expect(step).toHaveAttribute("title", step.textContent);
    expect(step.textContent.length).toBeLessThan(120);
  });

  it("shows the waiting words as plain text", () => {
    const { button } = card({ state: "waiting", waiting: { question_id: "q", since: 1 } });
    expect(within(button).getByText("waiting for your answer")).toBeInTheDocument();
  });

  it("is plain text, not a button, before the subtask has a worker", () => {
    const view = worker("w1", "o1", { state: "queued" });
    const model = { ...workerCard(view, 2, []), workerId: null };
    const { container } = renderWithStore(<BoardCard card={model} selected={false} onToggle={vi.fn()} />);
    expect(within(container).queryByRole("button")).toBeNull();
  });
});

describe("BoardCard elapsed time", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(1_010_000);
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("ticks for an active worker through the shared clock, and not for a finished one", () => {
    const running = workerCard(worker("w1", "o1", { state: "running", started_at: 1_000_000 }), 2, []);
    const done = workerCard(worker("w2", "o1", { state: "succeeded", started_at: 1_000_000, ended_at: 1_005_000 }), 2, []);
    renderWithStore(
      <>
        <BoardCard card={running} selected={false} onToggle={vi.fn()} />
        <BoardCard card={done} selected={false} onToggle={vi.fn()} />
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

  it("stops ticking when the card unmounts", () => {
    const running = workerCard(worker("w1", "o1", { state: "running", started_at: 1_000_000 }), 2, []);
    const { unmount } = renderWithStore(<BoardCard card={running} selected={false} onToggle={vi.fn()} />);
    const during = vi.getTimerCount();
    unmount();
    expect(vi.getTimerCount()).toBeLessThan(during);
  });
});
