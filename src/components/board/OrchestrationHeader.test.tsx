import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import type { OrchestrationSummary } from "../../bindings/OrchestrationSummary";
import { firstCommitBrief, summary, zeroTotals } from "../../test/fixtures";
import { OrchestrationHeader } from "./OrchestrationHeader";

function header(overrides: Partial<OrchestrationSummary> = {}, props: { planVersion?: number | null; activity?: { current: boolean; onOpen: () => void } } = {}) {
  return render(<OrchestrationHeader summary={summary("o1", overrides)} goalId="goal" {...props} />);
}

const leader: Partial<OrchestrationSummary> = {
  mode: "leader",
  stage: "running",
  orchestration_branch: "briareu/add-csv-1a2b3c4d",
};

describe("OrchestrationHeader", () => {
  it("shows the goal, the state words and the base as ref@sha, as the prototype's quiet line", () => {
    header({ goal: "Fix the login bug", base_commit: "0123456789abcdef", base_ref: "main", state: "running" });
    expect(screen.getByRole("heading", { level: 1, name: "Fix the login bug" })).toHaveAttribute("id", "goal");
    expect(screen.getByRole("heading", { level: 1 })).toHaveAttribute("title", "Fix the login bug");
    expect(screen.getByText("main@0123456")).toHaveAttribute("title", "0123456789abcdef");
    expect(screen.getByText("Running")).toBeInTheDocument();
  });

  it("shows a detached base commit without a ref, and a finished manual orchestration as finished", () => {
    header({ base_ref: null, state: "finished" });
    expect(screen.getByText("0123456")).toBeInTheDocument();
    expect(screen.getByText("Finished")).toBeInTheDocument();
  });

  it("marks a manual orchestration and says what that means in the quiet line", () => {
    header();
    expect(screen.getByText("manual")).toBeInTheDocument();
    expect(screen.getByText("every worker starts from the base commit")).toBeInTheDocument();
    expect(screen.getByText("results reach your folder when you apply them")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Leader activity" })).toBeNull();
  });

  it("shows the orchestration branch and the plan version of a leader orchestration", () => {
    header(leader, { planVersion: 2 });
    expect(screen.getByText("briareu/add-csv-1a2b3c4d")).toBeInTheDocument();
    expect(screen.getByText("plan v2")).toBeInTheDocument();
    expect(screen.queryByText("manual")).toBeNull();
  });

  it("says the stage of a leader orchestration in words", () => {
    const { unmount } = header({ ...leader, stage: "awaiting_approval" });
    expect(screen.getByText("Plan to approve")).toBeInTheDocument();
    unmount();
    header({ ...leader, stage: "leader_stopped" });
    expect(screen.getByText("Leader stopped")).toBeInTheDocument();
  });

  it("shows the totals as small text: cost spent and a short token count", () => {
    header({
      totals: { ...zeroTotals, usage: { input: 1234, output: 56, cache_read: 390_000, cache_write: 0 }, cost_usd: 0.43 },
    });
    expect(screen.getByText("$0.43")).toBeInTheDocument();
    expect(screen.getByText("spent")).toBeInTheDocument();
    expect(screen.getByText("391k")).toBeInTheDocument();
    expect(screen.getByText("tokens")).toBeInTheDocument();
  });

  it("draws the cost plain and says in a tooltip when it is an estimate or a lower bound (rule 13)", () => {
    const { unmount } = header({ totals: { ...zeroTotals, cost_usd: 0.25, cost_is_estimate: true, cost_partial: true } });
    expect(screen.getByText("spent")).toBeInTheDocument();
    expect(screen.queryByText(/est\./)).toBeNull();
    expect(screen.getByText("$0.25")).toHaveAttribute("title", expect.stringMatching(/estimate/));
    unmount();
    const final = header({ totals: { ...zeroTotals, cost_usd: 0.25 } });
    expect(final.container.querySelector("dd[title]")).toBeNull();
  });

  it("shows no totals when nothing has been spent yet", () => {
    header({ totals: { ...zeroTotals, cost_usd: null } });
    expect(screen.queryByText("spent")).toBeNull();
    expect(screen.queryByText("tokens")).toBeNull();
    expect(screen.queryByRole("term")).toBeNull();
  });

  it("shows the totals once there are tokens, even while the cost is unknown", () => {
    header({ totals: { ...zeroTotals, cost_usd: null, usage: { input: 5, output: 6, cache_read: 0, cache_write: 0 } } });
    expect(screen.getByText("-")).toBeInTheDocument();
    expect(screen.getByText("11")).toBeInTheDocument();
  });

  it("opens the Activity view from its icon button, and says when it is the current one", async () => {
    const onOpen = vi.fn();
    const user = userEvent.setup();
    const { unmount } = header(leader, { activity: { current: false, onOpen } });
    const button = screen.getByRole("button", { name: "Leader activity" });
    expect(button).not.toHaveAttribute("aria-current");
    await user.click(button);
    expect(onOpen).toHaveBeenCalledTimes(1);
    unmount();
    header(leader, { activity: { current: true, onOpen } });
    expect(screen.getByRole("button", { name: "Leader activity" })).toHaveAttribute("aria-current", "page");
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

  it("keeps a very long goal on one line, with the whole text in the tooltip", () => {
    header({ goal: "g".repeat(3000) });
    expect(screen.getByRole("heading", { level: 1 })).toHaveAttribute("title", "g".repeat(3000));
  });

  describe("the first commit Briareu made", () => {
    const base = "1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b";
    const line = /^First commit 1a2b3c4 made at your request on main at \d\d:\d\d: 128 files$/;

    it("adds the label beside the base commit of a leader orchestration, as plain text", () => {
      header({ ...leader, base_commit: base, first_commit: firstCommitBrief() });
      const label = screen.getByText("(your first commit, made with Briareu)");
      expect(label).not.toHaveAttribute("title");
      expect(label).not.toHaveAttribute("aria-hidden");
      expect(screen.queryByText(line)).toBeNull();
    });

    it("gives a manual orchestration's label the whole line as tooltip and hidden text", () => {
      header({ base_commit: base, first_commit: firstCommitBrief() });
      const hidden = screen.getByText(line);
      expect(hidden).toHaveClass("visually-hidden");
      const note = hidden.parentElement;
      expect(note).toHaveAttribute("title", hidden.textContent);
      expect(screen.getByText("(your first commit, made with Briareu)")).toHaveAttribute("aria-hidden", "true");
    });

    it("says nothing when the base commit is not that commit, or without first_commit", () => {
      const { unmount } = header({ ...leader, base_commit: "ffffffffffff", first_commit: firstCommitBrief() });
      expect(screen.queryByText(/your first commit/)).toBeNull();
      unmount();
      header({ ...leader, base_commit: base });
      expect(screen.queryByText(/your first commit/)).toBeNull();
    });
  });
});

describe("OrchestrationHeader, agent configuration", () => {
  const sentences: [string, Partial<OrchestrationSummary>][] = [
    ["Leader: your configuration \u00b7 Workers: isolated", { ...leader, config: { leader: "mine", workers: "isolated" } }],
    ["Leader: isolated \u00b7 Workers: your configuration", { ...leader, config: { leader: "isolated", workers: "mine" } }],
    ["Leader: your configuration \u00b7 Workers: your configuration", { ...leader, config: { leader: "mine", workers: "mine" } }],
    ["Workers: your configuration", { config: { leader: null, workers: "mine" } }],
  ];

  it.each(sentences)("says %s in a notice when a role loads the user's configuration", (sentence, overrides) => {
    header(overrides);
    const notice = screen.getByRole("status");
    expect(notice).toHaveTextContent("This orchestration loads your configuration");
    expect(notice).toHaveTextContent(sentence);
  });

  it("shows no notice when every role is isolated, in either mode", () => {
    const { unmount } = header({ ...leader, config: { leader: "isolated", workers: "isolated" } });
    expect(screen.queryByText("This orchestration loads your configuration")).toBeNull();
    unmount();
    header({ config: { leader: null, workers: "isolated" } });
    expect(screen.queryByText("This orchestration loads your configuration")).toBeNull();
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("shows it beside the bypass notice", () => {
    header({ permission_mode: "bypass_permissions", config: { leader: null, workers: "mine" } });
    expect(screen.getByText("Bypass permissions is on")).toBeInTheDocument();
    expect(screen.getByText("This orchestration loads your configuration")).toBeInTheDocument();
  });
});

