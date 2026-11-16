import { screen, within } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";

import type { NeedsYouItem } from "../../lib/needsYou";
import { leaderWorker, noApply, notice, planVersion, question, reviewSummary, summary } from "../../test/fixtures";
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

describe("NeedsYou: notices", () => {
  const noticeItem = (id: string, overrides: Parameters<typeof notice>[2] = {}): NeedsYouItem => ({
    kind: "notice",
    noticeId: id,
    notice: notice(id, "o1", overrides),
    key: `notice:${id}`,
  });
  const label = (workerId: string): string => (workerId === "w2" ? "s2" : "the leader");

  it("opens a single notice of conflict markers in place with its files, Dismiss and Undo last apply", async () => {
    const onUndo = vi.fn();
    const transport = readyTransport().on("dismiss_notice", notice("n1", "o1", { dismissed_at: 5_000 }));
    const { user } = renderWithStore(
      <NeedsYou
        orchestrationId="o1"
        items={[noticeItem("n1", { files: ["src/a.ts", "tests/b.ts"], apply_id: "a1" })]}
        collapsed={false}
        summary={summary("o1", { mode: "leader", apply: { ...noApply, undoable_apply_id: "a1" } })}
        onUndo={onUndo}
      />,
      transport,
    );
    expect(screen.getByText(/^Conflict markers in 2 files from the apply at \d\d:\d\d$/)).toBeInTheDocument();
    expect(screen.getByText("Resolve the markers in your editor; they can break your running project until you do.")).toBeInTheDocument();
    expect(screen.getByRole("list", { name: "Conflicting files" })).toHaveTextContent("src/a.tstests/b.ts");
    await user.click(screen.getByRole("button", { name: "Undo last apply" }));
    expect(onUndo).toHaveBeenCalledWith("a1");
    await user.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(transport.callsTo("dismiss_notice")[0]).toMatchObject({ params: { orchestration_id: "o1", notice_id: "n1" } });
  });

  it("offers no Undo when that apply can no longer be undone", () => {
    renderWithStore(
      <NeedsYou
        orchestrationId="o1"
        items={[noticeItem("n1", { apply_id: "a1" })]}
        collapsed={false}
        summary={summary("o1", { mode: "leader", apply: { ...noApply, undoable_apply_id: "a2" } })}
        onUndo={vi.fn()}
      />,
    );
    expect(screen.queryByRole("button", { name: "Undo last apply" })).toBeNull();
    expect(screen.getByRole("button", { name: "Dismiss" })).toBeInTheDocument();
  });

  it("shows a git remote command as one line with the command and Dismiss", () => {
    show([noticeItem("n2", { kind: "git_remote_command", command: "git push origin briareu/x", worker_id: "w2", files: [] })]);
    const row = screen.getByRole("region", { name: "Needs you" });
    expect(row).toHaveTextContent("ran a git command that reaches beyond its folder");
    expect(row).toHaveTextContent("git push origin briareu/x");
    expect(screen.getByRole("button", { name: "Dismiss" })).toBeInTheDocument();
  });

  it("says the repository changed while a worker ran, with one line per change (Design 8.2)", () => {
    renderWithStore(
      <NeedsYou
        orchestrationId="o1"
        items={[
          noticeItem("n3", {
            kind: "repository_changed",
            worker_id: "w2",
            files: [],
            refs: [
              { name: "refs/heads/main", change: "moved", from: "4f2a91c0000", to: "9e01b7a0000" },
              { name: "refs/heads/brandnew", change: "created", from: null, to: "9e01b7a0000" },
              { name: "refs/heads/old", change: "deleted", from: "1111111", to: null },
              { name: "refs/heads/other-new", change: "broken", from: null, to: null },
            ],
            head: { from: "refs/heads/main", to: "refs/heads/other" },
          }),
        ]}
        collapsed={false}
        workerLabel={label}
      />,
    );
    expect(screen.getByText("Your repository changed while s2 was running")).toBeInTheDocument();
    expect(screen.getByText("Briareu did not make these changes. If you did not either, check your repository.")).toBeInTheDocument();
    expect(screen.getByText("main moved 4f2a91c -> 9e01b7a")).toBeInTheDocument();
    expect(screen.getByText("New branch brandnew")).toBeInTheDocument();
    expect(screen.getByText("Branch old deleted")).toBeInTheDocument();
    expect(screen.getByText("Broken ref other-new")).toBeInTheDocument();
    expect(screen.getByText("HEAD now points at other (was main)")).toBeInTheDocument();
  });

  it("names the leader when the notice is about it", () => {
    renderWithStore(
      <NeedsYou
        orchestrationId="o1"
        items={[noticeItem("n3", { kind: "repository_changed", worker_id: "leader", files: [], refs: [] })]}
        collapsed={false}
        workerLabel={label}
      />,
    );
    expect(screen.getByText("Your repository changed while the leader was running")).toBeInTheDocument();
  });

  it("says why the repository could not be checked, with Dismiss", () => {
    renderWithStore(
      <NeedsYou
        orchestrationId="o1"
        items={[noticeItem("n4", { kind: "repository_unchecked", worker_id: "w2", files: [], message: "git timed out" })]}
        collapsed={false}
        workerLabel={label}
      />,
    );
    expect(screen.getByText("Briareu could not check your repository after s2: git timed out")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Dismiss" })).toBeInTheDocument();
  });

  it("lists several items one line each: Show opens a notice with details in place, Dismiss acts at once", async () => {
    const transport = readyTransport().on("dismiss_notice", notice("n2", "o1", { dismissed_at: 5_000 }));
    const { user } = renderWithStore(
      <NeedsYou
        orchestrationId="o1"
        items={[noticeItem("n1", { files: ["a.ts"] }), noticeItem("n2", { kind: "git_remote_command", command: "git fetch", files: [] })]}
        collapsed={false}
      />,
      transport,
    );
    expect(screen.getAllByRole("button").map((button) => button.textContent)).toEqual(["Show", "Dismiss"]);
    await user.click(screen.getByRole("button", { name: "Show" }));
    expect(screen.getByRole("list", { name: "Conflicting files" })).toHaveTextContent("a.ts");
    const rowDismiss = screen.getAllByRole("button", { name: "Dismiss" }).find((button) => button.dataset["needsAction"] === "notice:n2");
    expect(rowDismiss).toBeDefined();
    await user.click(rowDismiss as HTMLElement);
    expect(transport.callsTo("dismiss_notice")[0]).toMatchObject({ params: { notice_id: "n2" } });
  });

  it("keeps a notice whose rows are not held yet as a line with Dismiss disabled", () => {
    show([{ kind: "notice", noticeId: null, notice: null, key: "notice:unread:1" }]);
    expect(screen.getByText("Something needs your attention")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Dismiss" })).toBeDisabled();
  });

  it("says when a notice could not be dismissed", async () => {
    const transport = readyTransport();
    transport.fail("dismiss_notice", { code: "internal", message: "no such notice" });
    const { user } = show([noticeItem("n2", { kind: "git_remote_command", command: "git fetch", files: [] })], false, transport);
    await user.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(await screen.findByText("The notice could not be dismissed.")).toBeInTheDocument();
  });
});
