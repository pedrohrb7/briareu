import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import { summary, zeroTotals } from "../../test/fixtures";
import { OrchestrationHeader } from "./OrchestrationHeader";

function header(overrides: Partial<OrchestrationSummary> = {}) {
  return render(<OrchestrationHeader summary={summary("o1", overrides)} goalId="goal" />);
}

describe("OrchestrationHeader", () => {
  it("shows the goal, the base commit (short SHA and ref) and the state", () => {
    header({ goal: "Fix the login bug", base_commit: "0123456789abcdef", base_ref: "main", state: "running" });
    expect(screen.getByRole("heading", { level: 1, name: "Fix the login bug" })).toHaveAttribute("id", "goal");
    const commit = screen.getByText("0123456 on main");
    expect(commit).toHaveAttribute("title", "0123456789abcdef");
    expect(screen.getByText("Running")).toBeInTheDocument();
  });

  it("shows a detached base commit without a ref, and a finished orchestration as finished", () => {
    header({ base_ref: null, state: "finished" });
    expect(screen.getByText("0123456")).toBeInTheDocument();
    expect(screen.getByText("Finished")).toBeInTheDocument();
  });

  it("shows tokens and cost as final when every number is final", () => {
    header({
      totals: { ...zeroTotals, usage: { input: 1234, output: 56, cache_read: 0, cache_write: 0 }, cost_usd: 0.5 },
    });
    expect(screen.getByText("in 1,234 / out 56")).toBeInTheDocument();
    expect(screen.getByText("$0.5000")).toBeInTheDocument();
  });

  it("marks totals that are estimates (rule 13) and costs that are only a lower bound", () => {
    header({
      totals: {
        usage: { input: 10, output: 5, cache_read: 0, cache_write: 0 },
        cost_usd: 0.25,
        usage_is_estimate: true,
        cost_is_estimate: true,
        cost_partial: true,
      },
    });
    expect(screen.getByText("in 10 / out 5 (est.)")).toBeInTheDocument();
    expect(screen.getByText("$0.2500 (est., partial)")).toBeInTheDocument();
  });

  it("shows the allowlist read-only (rule 9a), or says it is empty", () => {
    const { unmount } = header({ allowed_commands: ["npm test", "cargo test"] });
    const list = screen.getByRole("list");
    expect(within(list).getAllByRole("listitem").map((item) => item.textContent)).toEqual(["npm test", "cargo test"]);
    expect(screen.getByRole("region", { name: "Allowed commands" })).toBeInTheDocument();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.queryByRole("button", { name: /add|remove|edit/i })).toBeNull();
    unmount();

    header({ allowed_commands: [] });
    expect(screen.getByText(/^None\. Workers can only run read-only commands/)).toBeInTheDocument();
  });

  it("warns when bypass permissions is on (rule 9), and only then", () => {
    const { unmount } = header({ permission_mode: "bypass_permissions" });
    expect(screen.getByText("Bypass permissions is on")).toBeInTheDocument();
    unmount();
    header({ permission_mode: "accept_edits" });
    expect(screen.queryByText("Bypass permissions is on")).toBeNull();
  });

  it("tells the user when the repository is missing, naming the path", () => {
    header({ repo_missing: true, repo_path: "/work/gone" });
    expect(screen.getByRole("status")).toHaveTextContent("Repository folder not found");
    expect(screen.getByRole("status")).toHaveTextContent("/work/gone");
  });

  it("does not show the missing-repository notice for a repository that is there", () => {
    header({ repo_missing: false });
    expect(screen.queryByText("Repository folder not found")).toBeNull();
  });

  it("keeps a very long goal and path inside the header (the full text stays in the tooltip)", () => {
    header({ goal: "g".repeat(3000), repo_path: `/work/${"deep/".repeat(60)}repo` });
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("g".repeat(3000));
    expect(screen.getByTitle(/\/work\/deep/)).toBeInTheDocument();
  });
});

describe("OrchestrationHeader, a long goal", () => {
  it("offers the rest of a goal that does not fit in two lines, and folds it back", async () => {
    const scroll = vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockReturnValue(200);
    const client = vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(84);
    const user = userEvent.setup();
    header({ goal: "A very long goal. ".repeat(100) });

    const show = await screen.findByRole("button", { name: "Show full goal" });
    expect(show).toHaveAttribute("aria-expanded", "false");
    await user.click(show);
    expect(screen.getByRole("button", { name: "Show less" })).toHaveAttribute("aria-expanded", "true");
    await user.click(screen.getByRole("button", { name: "Show less" }));
    expect(screen.getByRole("button", { name: "Show full goal" })).toBeInTheDocument();

    scroll.mockRestore();
    client.mockRestore();
  });

  it("offers nothing for a goal that fits", () => {
    header({ goal: "Short goal" });
    expect(screen.queryByRole("button", { name: /goal|less/i })).toBeNull();
  });
});
