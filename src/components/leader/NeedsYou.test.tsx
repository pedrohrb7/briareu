import { screen, within } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";

import type { NeedsYouItem } from "../../lib/needsYou";
import { leaderWorker, planVersion, question, reviewSummary, summary } from "../../test/fixtures";
import { detail, readyTransport, renderWithStore } from "../../test/render";
import { NeedsYou } from "./NeedsYou";
import { focusNeedsItem } from "./needsFocus";

const plan: NeedsYouItem = { kind: "plan", version: 1, plan: planVersion("o1", 1, []), replan: false, key: "plan:1" };
const asked = (ref: string, overrides: Parameters<typeof question>[2] = {}): NeedsYouItem => ({
  kind: "question",
  ref,
  question: question("o1", ref, overrides),
  origin: null,
  key: `question:${ref}`,
});
const fromWorker = asked("q2", {
  asked_by: { worker_id: "w3", role: "worker", subtask_ref: "s3", subtask_title: "Export button" },
  question: "Should the export include archived sales?",
});

function show(items: NeedsYouItem[], collapsed = false, transport = readyTransport()) {
  return renderWithStore(<NeedsYou orchestrationId="o1" items={items} collapsed={collapsed} />, transport);
}

describe("NeedsYou", () => {
  it("renders nothing when nothing waits", () => {
    show([]);
    expect(screen.queryByRole("region", { name: "Needs you" })).toBeNull();
  });

  it("is a region named Needs you with one line per item, in the order given", () => {
    show([plan, fromWorker, asked("q3", { question: "Which database?" })]);
    const region = screen.getByRole("region", { name: "Needs you" });
    const rows = within(region).getAllByRole("button");
    expect(rows.map((row) => row.textContent)).toEqual(["Review", "Answer", "Answer"]);
    expect(region).toHaveTextContent("Plan to approve");
    expect(region).toHaveTextContent("Export button asks: Should the export include archived sales?");
    expect(region).toHaveTextContent("The leader asks: Which database?");
  });

  it("says a replan is a change to approve, and a summary is a result to approve", () => {
    show([{ ...plan, version: 3, replan: true }, { kind: "summary", summaryId: "r1", summary: reviewSummary("o1", "r1", 2), key: "summary:r1" }]);
    expect(screen.getByText("Change to approve")).toBeInTheDocument();
    expect(screen.getByText("Result to approve")).toBeInTheDocument();
    expect(screen.getByText(/round 2/)).toBeInTheDocument();
  });

  it("makes the first action primary and leaves the others plain", () => {
    show([plan, fromWorker]);
    const [first, second] = screen.getAllByRole("button");
    expect(first).toHaveAttribute("data-variant", "primary");
    expect(second).toHaveAttribute("data-variant", "secondary");
  });

  it("collapses to the first item with how many more there are, when an inspector is open", () => {
    show([plan, fromWorker, asked("q3")], true);
    expect(screen.getAllByRole("button")).toHaveLength(1);
    expect(screen.getByText("and 2 more")).toBeInTheDocument();
    expect(screen.getByText("Plan to approve")).toBeInTheDocument();
  });

  it("counts the wait of a question only in the list of several items, and without the word waiting", () => {
    show([asked("q1", { created_at: Date.now() - 6 * 60_000 }), asked("q2", { created_at: Date.now() - 60_000 })]);
    expect(screen.getByText("6 min")).toBeInTheDocument();
    expect(screen.getByText("1 min")).toBeInTheDocument();
    expect(screen.queryByText(/waiting/)).toBeNull();
  });

  it("opens a single question in place, with the wait, and keeps the collapsed list to one line without it", () => {
    const { unmount } = show([asked("q1", { created_at: Date.now() - 3 * 60_000 })]);
    expect(screen.getByText("waiting 3 min")).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Your answer" })).toBeInTheDocument();
    unmount();
    show([asked("q1", { created_at: Date.now() - 3 * 60_000 }), asked("q2")], true);
    expect(screen.queryByText(/min$/)).toBeNull();
    expect(screen.queryByRole("textbox")).toBeNull();
  });

  it("names the worker's subtask as the asker when the leader forwards its question", () => {
    const origin = question("o1", "q2", {
      asked_by: { worker_id: "w3", role: "worker", subtask_ref: "s3", subtask_title: "Export button" },
      addressed_to: "leader",
    });
    const forwarded: NeedsYouItem = {
      kind: "question",
      ref: "q4",
      question: question("o1", "q4", { question: "Should the export include archived sales?", forwards_question_id: origin.id }),
      origin,
      key: "question:q4",
    };
    show([forwarded, plan], true);
    expect(screen.getByRole("region", { name: "Needs you" })).toHaveTextContent("Export button asks: Should the export include archived sales?");
    expect(screen.queryByText("The leader")).toBeNull();
  });

  it("says a forwarded question is asked through the leader when it is open", () => {
    const origin = question("o1", "q2", {
      asked_by: { worker_id: "w3", role: "worker", subtask_ref: "s3", subtask_title: "Export button" },
      addressed_to: "leader",
    });
    show([{ kind: "question", ref: "q4", question: question("o1", "q4", { forwards_question_id: origin.id }), origin, key: "question:q4" }]);
    expect(screen.getByRole("region", { name: "Needs you" })).toHaveTextContent("Export button asks, through the leader");
  });

  it("moves focus to the answer box of an open question, and to the action of a row", () => {
    const { unmount } = show([fromWorker]);
    expect(focusNeedsItem("question:q2")).toBe(true);
    expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Your answer" }));
    unmount();
    show([plan, fromWorker], false);
    expect(focusNeedsItem("question:q2")).toBe(true);
    expect(document.activeElement).toHaveAttribute("data-needs-action", "question:q2");
  });

  it("disables Review only when the page cannot open what it reviews", () => {
    show([plan]);
    expect(screen.getByRole("button", { name: "Review" })).toBeDisabled();
  });

  it("opens a plan from Review, and a question from Answer in place of its row", async () => {
    const onReview = vi.fn();
    const { user } = renderWithStore(<NeedsYou orchestrationId="o1" items={[{ ...plan, version: 3 }, fromWorker]} collapsed={false} onReview={onReview} />);
    const [review, answer] = screen.getAllByRole("button");
    expect(review).toBeEnabled();
    expect(answer).toBeEnabled();
    await user.click(review as HTMLElement);
    expect(onReview).toHaveBeenCalledExactlyOnceWith(3);
    expect(screen.queryByRole("textbox")).toBeNull();
    await user.click(answer as HTMLElement);
    expect(screen.getByText("Should the export include archived sales?")).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Your answer" })).toBeInTheDocument();
  });

  it("opens the summary from Review", async () => {
    const onReviewSummary = vi.fn();
    const { user } = renderWithStore(
      <NeedsYou
        orchestrationId="o1"
        items={[{ kind: "summary", summaryId: "r1", summary: reviewSummary("o1", "r1"), key: "summary:r1" }]}
        collapsed={false}
        onReviewSummary={onReviewSummary}
      />,
    );
    await user.click(screen.getByRole("button", { name: "Review" }));
    expect(onReviewSummary).toHaveBeenCalledOnce();
  });

  it("leaves the collapsed form through the page when Answer is pressed beside the inspector", async () => {
    const onExpand = vi.fn();
    const { user } = renderWithStore(<NeedsYou orchestrationId="o1" items={[fromWorker, plan]} collapsed onExpand={onExpand} />);
    await user.click(screen.getByRole("button", { name: "Answer" }));
    expect(onExpand).toHaveBeenCalledOnce();
  });

  describe("an open question", () => {
    const withSuggestion = asked("q1", {
      question: "Labels on screen or database field names?",
      context: "The export is for people.",
      suggestion: "the labels on screen",
    });

    it("shows the question, its context and the leader's suggestion, which fills the answer box", async () => {
      const { user } = show([withSuggestion]);
      expect(screen.getByText("Labels on screen or database field names?")).toBeInTheDocument();
      expect(screen.getByText("The export is for people.")).toBeInTheDocument();
      expect(screen.getByText(/Suggests: the labels on screen/)).toBeInTheDocument();
      await user.click(screen.getByRole("button", { name: "Use suggestion" }));
      expect(screen.getByRole("textbox", { name: "Your answer" })).toHaveValue("the labels on screen");
    });

    it("sends the answer with Enter, trimmed, and empties the box", async () => {
      const transport = readyTransport().on("answer_question", question("o1", "q1", { state: "answered", answer: "labels" }));
      const { user } = show([withSuggestion], false, transport);
      const box = screen.getByRole("textbox", { name: "Your answer" });
      await user.type(box, "  labels {Enter}");
      expect(transport.callsTo("answer_question")[0]).toEqual({
        method: "answer_question",
        params: { question_id: withSuggestion.kind === "question" ? withSuggestion.question?.id : "", answer: "labels" },
      });
      expect(box).toHaveValue("");
    });

    it("refuses an empty answer without calling the core", async () => {
      const transport = readyTransport();
      const { user } = show([withSuggestion], false, transport);
      await user.click(screen.getByRole("button", { name: "Send" }));
      expect(screen.getByText("Write an answer first.")).toBeInTheDocument();
      expect(transport.callsTo("answer_question")).toHaveLength(0);
    });

    it("keeps the answer and says why when the core refuses it", async () => {
      const transport = readyTransport().fail("answer_question", { code: "conflict", message: "the question was closed" });
      const { user } = show([withSuggestion], false, transport);
      await user.type(screen.getByRole("textbox", { name: "Your answer" }), "labels");
      await user.click(screen.getByRole("button", { name: "Send" }));
      expect(await screen.findByText(/Could not send the answer. the question was closed/)).toBeInTheDocument();
      expect(screen.getByRole("textbox", { name: "Your answer" })).toHaveValue("labels");
    });

    it("shows the worker's own words when the leader put the question differently", () => {
      const origin = question("o1", "q2", {
        asked_by: { worker_id: "w3", role: "worker", subtask_ref: "s3", subtask_title: "Export button" },
        addressed_to: "leader",
        question: "include archived?",
      });
      show([{ kind: "question", ref: "q4", question: question("o1", "q4", { question: "Should the export include archived sales?", forwards_question_id: origin.id }), origin, key: "question:q4" }]);
      expect(screen.getByText("Export button asked the leader:")).toBeInTheDocument();
      expect(screen.getByText(/include archived\?$/)).toBeInTheDocument();
    });
  });

  it("says what a replan changes, from its diff", () => {
    const diff = {
      added: [{ ref: "s5", title: "README section" }],
      removed: [],
      changed: [{ ref: "s3", title: "Export button", fields: ["brief" as const] }],
      rerun: [],
    };
    show([{ kind: "plan", version: 3, plan: planVersion("o1", 3, [], { diff }), replan: true, key: "plan:3" }]);
    expect(screen.getByRole("region", { name: "Needs you" })).toHaveTextContent("Change to approve \u00b7 s3 changed, 1 added");
  });

  it("names several changed subtasks, removals and reruns", () => {
    const diff = {
      added: [],
      removed: [{ ref: "s4", title: "Four" }],
      changed: [
        { ref: "s2", title: "Two", fields: ["title" as const] },
        { ref: "s3", title: "Three", fields: ["brief" as const] },
      ],
      rerun: [{ ref: "s5", title: "Five" }],
    };
    show([{ kind: "plan", version: 3, plan: planVersion("o1", 3, [], { diff }), replan: true, key: "plan:3" }]);
    expect(screen.getByRole("region", { name: "Needs you" })).toHaveTextContent("s2 and s3 changed, 1 removed, s5 to run again");
  });

  it("says why the leader stopped and opens its activity, as states.html draws it", async () => {
    const onActivity = vi.fn();
    const leader = leaderWorker("lw", "o1", { state: "failed", hints: [{ kind: "log_in" }] });
    const { user } = renderWithStore(
      <NeedsYou orchestrationId="o1" items={[{ kind: "leader", action: "restart", key: "leader:restart" }]} collapsed={false} leader={leader} onActivity={onActivity} />,
    );
    expect(screen.getByText(/Claude Code is probably not signed in\..*Running workers continue; nothing new starts until the leader is back\./)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Leader activity" }));
    expect(onActivity).toHaveBeenCalledOnce();
  });

  it("names the subtasks that were running when the app closed, and offers Cancel orchestration beside Resume", async () => {
    const { user } = renderWithStore(
      <NeedsYou
        orchestrationId="o1"
        items={[{ kind: "leader", action: "resume", key: "leader:resume" }]}
        collapsed={false}
        summary={summary("o1", { mode: "leader", stage: "interrupted" })}
        interruptedRefs={["s2", "s3"]}
      />,
    );
    expect(screen.getByText("s2 and s3 were running")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Cancel orchestration" }));
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
  });

  it("brings the leader back from the row of a stopped or interrupted leader", async () => {
    const transport = readyTransport().on("restart_leader", detail("o1"));
    const { user } = show([{ kind: "leader", action: "restart", key: "leader:restart" }], false, transport);
    expect(screen.getByText("The leader stopped")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Restart leader" }));
    expect(transport.callsTo("restart_leader")[0]).toEqual({ method: "restart_leader", params: { orchestration_id: "o1" } });
  });

  it("offers Resume for a leader interrupted when the app closed", () => {
    show([{ kind: "leader", action: "resume", key: "leader:resume" }]);
    expect(screen.getByText("Interrupted")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Resume" })).toBeEnabled();
  });

  it("shows the reason in a toast when the leader cannot be restarted", async () => {
    const transport = readyTransport().fail("restart_leader", { code: "leader_unavailable", message: "claude is not installed" });
    const { user } = show([{ kind: "leader", action: "restart", key: "leader:restart" }], false, transport);
    await user.click(screen.getByRole("button", { name: "Restart leader" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Could not bring the leader back.");
    expect(alert).toHaveTextContent("claude is not installed");
  });

  it("does not take focus when an item appears", async () => {
    function Appears() {
      const [items, setItems] = useState<NeedsYouItem[]>([]);
      return (
        <>
          <button
            type="button"
            onClick={() => {
              setItems([plan]);
            }}
          >
            Add
          </button>
          <NeedsYou orchestrationId="o1" items={items} collapsed={false} />
        </>
      );
    }
    const { user } = renderWithStore(<Appears />);
    await user.click(screen.getByRole("button", { name: "Add" }));
    expect(screen.getByRole("region", { name: "Needs you" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Add" })).toHaveFocus();
  });
});
