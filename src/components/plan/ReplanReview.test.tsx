import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import type { PlanDiff } from "../../bindings/PlanDiff";
import type { PlanVersionView } from "../../bindings/PlanVersionView";
import { planSubtask, planVersion, subtask } from "../../test/fixtures";
import { mockLayout } from "../../test/layout";
import { afterApproval, firstPlanSubtasks, MINUTE, openReview, reviewSummary, serveReview } from "../../test/planReview";

let restoreLayout: () => void;
beforeEach(() => {
  restoreLayout = mockLayout({ viewport: 4000, row: 40 });
});
afterEach(() => {
  restoreLayout();
});

const OLD_BRIEF = 'Add an "Export CSV" button to the report toolbar that calls the endpoint with the active filters and downloads the file. Disable it while it loads.';
const NEW_SENTENCE = "Hide it below 640 px wide; the mobile toolbar keeps its current actions.";

/** replan.html: s1 and s2 accepted, s3 running with a brief that changes, s4 untouched, s5 added. */
function approvedPlan(): PlanVersionView {
  const [s1 = planSubtask("s1"), s2 = planSubtask("s2"), s3 = planSubtask("s3"), s4 = planSubtask("s4")] = firstPlanSubtasks();
  return planVersion("o1", 2, [s1, s2, { ...s3, brief: OLD_BRIEF }, s4], { status: "approved", based_on: 1 });
}

function proposal(overrides: Partial<PlanVersionView> = {}): PlanVersionView {
  const [s1 = planSubtask("s1"), s2 = planSubtask("s2"), s3 = planSubtask("s3"), s4 = planSubtask("s4")] = approvedPlan().subtasks;
  return planVersion(
    "o1",
    4,
    [
      s1,
      s2,
      { ...s3, brief: `${OLD_BRIEF} ${NEW_SENTENCE}` },
      s4,
      planSubtask("s5", {
        title: "README section",
        brief: 'Document the CSV export in README.md under "Reports".',
        model: "claude-haiku-5-5",
        depends_on: ["s3"],
      }),
    ],
    {
      based_on: 2,
      created_at: Date.now() - MINUTE,
      rationale: "s3 is running with the old brief, so it has to change. s5 adds the README section.",
      diff: {
        added: [{ ref: "s5", title: "README section" }],
        removed: [],
        changed: [{ ref: "s3", title: "Export button", fields: ["brief"] }],
        rerun: [],
      },
      ...overrides,
    },
  );
}

const rejectedWithFeedback = (): PlanVersionView =>
  planVersion("o1", 3, [planSubtask("s1")], {
    status: "rejected",
    based_on: 2,
    feedback: "keep the export button out of the mobile toolbar.",
    decided_at: Date.now() - 4 * MINUTE,
  });

const subtasks = () => [
  subtask("s1", { title: "Export endpoint", status: "accepted", model: "claude-sonnet-5-5" }),
  subtask("s2", { title: "CSV formatter", status: "accepted", model: "claude-haiku-5-5" }),
  subtask("s3", { title: "Export button", status: "active", attempts: 1, held_by_version: 4, dependsOn: ["s1"] }),
  subtask("s4", { title: "Endpoint tests", status: "planned", dependsOn: ["s1", "s3"] }),
];

const waiting = () =>
  reviewSummary({ needs_user: { plan_version: 4, questions: [], review: null, leader_action: null, notices: 0 }, stage: "awaiting_approval" });

function serve(plan = proposal()) {
  return serveReview({ summary: waiting(), plans: [approvedPlan(), rejectedWithFeedback(), plan], subtasks: subtasks() });
}

async function openChange(transport = serve()) {
  const ui = openReview(transport);
  await ui.user.click(await within(await screen.findByRole("region", { name: "Needs you" })).findByRole("button", { name: "Review" }));
  await screen.findByRole("heading", { name: "The leader proposes a change" });
  return { ...ui, transport };
}

const table = () => screen.getByRole("table", { name: "Subtasks of the plan with the changes" });
function rowOf(ref: string): HTMLElement {
  const found = within(table())
    .getAllByRole("row")
    .find((row) => row.querySelector('[role="cell"]')?.textContent === ref);
  if (found === undefined) {
    throw new Error(`no row for ${ref}`);
  }
  return found;
}

describe("a change waiting in Needs you", () => {
  it("says what changed and opens the change from Review", async () => {
    const { user } = openReview(serve());
    const needs = await screen.findByRole("region", { name: "Needs you" });
    expect(needs).toHaveTextContent("Change to approve · s3 changed, 1 added");
    // The header does not call it a plan.
    expect(screen.getByText("Replan to approve")).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "The leader proposes a change" })).toBeNull();

    await user.click(within(needs).getByRole("button", { name: "Review" }));
    expect(await screen.findByRole("heading", { level: 2, name: "The leader proposes a change" })).toBeInTheDocument();
    // The change is the main area now; its row is not repeated in the inbox.
    expect(screen.queryByRole("region", { name: "Needs you" })).toBeNull();
    expect(screen.queryByRole("navigation", { name: "Views" })).toBeNull();
  });

  it("goes back to the board without deciding, and the row is still there", async () => {
    const { user } = await openChange();
    await user.click(screen.getByRole("button", { name: "Back to the board" }));
    expect(screen.queryByRole("heading", { name: "The leader proposes a change" })).toBeNull();
    expect(await screen.findByRole("region", { name: "Needs you" })).toHaveTextContent("Change to approve");
    expect(screen.getByRole("navigation", { name: "Views" })).toBeInTheDocument();
  });
});

describe("the change", () => {
  it("heads it with the version and the counts, the user's feedback and the rationale", async () => {
    await openChange();
    expect(screen.getByText("version 4 · 1 changed · 1 added")).toBeInTheDocument();
    expect(screen.getByText("You, 4 min ago:")).toBeInTheDocument();
    expect(screen.getByText("keep the export button out of the mobile toolbar.")).toBeInTheDocument();
    expect(screen.getByText(/s3 is running with the old brief/)).toBeInTheDocument();
  });

  it("says nothing of feedback when there was none", async () => {
    openReview(serveReview({ summary: waiting(), plans: [approvedPlan(), proposal()], subtasks: subtasks() }));
    await userEvent.setup().click(await screen.findByRole("button", { name: "Review" }));
    await screen.findByRole("heading", { name: "The leader proposes a change" });
    expect(screen.queryByText(/^You,/)).toBeNull();
  });

  it("names what each subtask does in the Change column", async () => {
    await openChange();
    expect(within(rowOf("s1")).getByRole("cell", { name: "accepted" })).toBeInTheDocument();
    expect(within(rowOf("s2")).getByRole("cell", { name: "accepted" })).toBeInTheDocument();
    expect(within(rowOf("s3")).getByRole("cell", { name: "brief changed" })).toBeInTheDocument();
    expect(within(rowOf("s4")).getByRole("cell", { name: "unchanged" })).toBeInTheDocument();
    expect(within(rowOf("new")).getByRole("cell", { name: "added" })).toBeInTheDocument();
    // Refs, short models, and when each one runs.
    expect(within(rowOf("s3")).getByRole("cell", { name: "after s1" })).toBeInTheDocument();
    expect(within(rowOf("s4")).getByRole("cell", { name: "after s1, s3" })).toBeInTheDocument();
    expect(within(rowOf("new")).getByRole("cell", { name: "after s3" })).toBeInTheDocument();
    expect(within(rowOf("new")).getByText("haiku-5-5")).toBeInTheDocument();
  });

  it("tints the rows that change and the rows that are added, and no other", async () => {
    await openChange();
    expect(rowOf("s3")).toHaveAttribute("data-change", "changed");
    expect(rowOf("new")).toHaveAttribute("data-change", "added");
    for (const ref of ["s1", "s2", "s4"]) {
      expect(rowOf(ref)).not.toHaveAttribute("data-change");
    }
  });

  it("highlights what the new brief adds and nothing else", async () => {
    await openChange();
    const row = rowOf("s3");
    const added = within(row).getByText(NEW_SENTENCE);
    expect(added.tagName).toBe("MARK");
    // The old words are there, not highlighted.
    expect(within(row).queryByText(/Disable it while it loads\./)?.tagName).not.toBe("MARK");
    expect(row).toHaveTextContent(OLD_BRIEF);
  });

  it("warns that a running subtask restarts, as the next attempt", async () => {
    await openChange();
    expect(within(rowOf("s3")).getByText("running now, approving restarts it as attempt 2")).toBeInTheDocument();
  });

  it("does not warn about a subtask that is not running", async () => {
    const idle = subtasks().map((one) => (one.ref === "s3" ? { ...one, status: "ready" as const } : one));
    openReview(serveReview({ summary: waiting(), plans: [approvedPlan(), proposal()], subtasks: idle }));
    await userEvent.setup().click(await screen.findByRole("button", { name: "Review" }));
    await screen.findByRole("heading", { name: "The leader proposes a change" });
    expect(screen.queryByText(/approving restarts it/)).toBeNull();
  });

  it("writes several changed fields in one phrase", async () => {
    const diff: PlanDiff = {
      added: [],
      removed: [],
      changed: [
        { ref: "s3", title: "Export button", fields: ["title", "brief"] },
        { ref: "s4", title: "Endpoint tests", fields: ["depends_on", "model"] },
      ],
      rerun: [],
    };
    openReview(serveReview({ summary: waiting(), plans: [approvedPlan(), proposal({ diff })], subtasks: subtasks() }));
    await userEvent.setup().click(await screen.findByRole("button", { name: "Review" }));
    await screen.findByRole("heading", { name: "The leader proposes a change" });
    expect(within(rowOf("s3")).getByRole("cell", { name: "title and brief changed" })).toBeInTheDocument();
    expect(within(rowOf("s4")).getByRole("cell", { name: "model and dependencies changed" })).toBeInTheDocument();
    expect(screen.getByText("version 4 · 2 changed")).toBeInTheDocument();
  });

  it("shows a subtask that runs again, and one that is removed, in the same words", async () => {
    const diff: PlanDiff = {
      added: [],
      removed: [{ ref: "s4", title: "Endpoint tests" }],
      changed: [],
      rerun: [{ ref: "s3", title: "Export button" }],
    };
    const plan = proposal({ diff });
    plan.subtasks = plan.subtasks.filter((one) => one.ref !== "s4" && one.ref !== "s5").map((one) => (one.ref === "s3" ? { ...one, rerun: true, brief: OLD_BRIEF } : one));
    const failed = subtasks().map((one) => (one.ref === "s3" ? { ...one, status: "failed" as const } : one.ref === "s4" ? { ...one, status: "active" as const } : one));
    openReview(serveReview({ summary: waiting(), plans: [approvedPlan(), plan], subtasks: failed }));
    await userEvent.setup().click(await screen.findByRole("button", { name: "Review" }));
    await screen.findByRole("heading", { name: "The leader proposes a change" });

    expect(within(rowOf("s3")).getByRole("cell", { name: "rerun" })).toBeInTheDocument();
    const removed = rowOf("s4");
    expect(within(removed).getByRole("cell", { name: /^removed/ })).toBeInTheDocument();
    expect(within(removed).getByText("running now, approving stops it")).toBeInTheDocument();
    expect(removed).toHaveAttribute("data-change", "removed");
    expect(within(removed).queryByRole("button")).toBeNull();
    expect(screen.getByText("version 4 · 1 removed · 1 to run again")).toBeInTheDocument();
  });

  it("keeps the footer to feedback and approving, with the reassurance about what keeps running", async () => {
    await openChange();
    expect(screen.getByText("Work this change does not touch keeps running while you decide.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Send feedback" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Approve change" })).toBeEnabled();
    expect(screen.queryByRole("button", { name: "Approve plan" })).toBeNull();
    // Cancelling is the header menu's, as in replan.html.
    expect(screen.queryByRole("button", { name: "Cancel orchestration" })).toBeNull();
  });

  it("approves it as it is", async () => {
    const plan = proposal();
    const { user, transport } = await openChange(serve(plan).on("approve_plan", afterApproval([approvedPlan(), plan])));
    await user.click(screen.getByRole("button", { name: "Approve change" }));
    expect(transport.callsTo("approve_plan")).toEqual([{ method: "approve_plan", params: { orchestration_id: "o1", version: 4 } }]);
    expect(await screen.findByRole("navigation", { name: "Views" })).toBeInTheDocument();
  });

  it("sends feedback on it", async () => {
    const { user, transport } = await openChange(serve().on("reject_plan", afterApproval([approvedPlan()])));
    await user.click(screen.getByRole("button", { name: "Send feedback" }));
    await user.type(screen.getByRole("textbox", { name: "Feedback" }), "Leave s3 alone{Control>}{Enter}{/Control}");
    expect(transport.callsTo("reject_plan")).toEqual([
      { method: "reject_plan", params: { orchestration_id: "o1", version: 4, feedback: "Leave s3 alone" } },
    ]);
  });
});

describe("editing the change", () => {
  it("offers Edit and More on the subtasks that can change, and on none that are accepted", async () => {
    await openChange();
    expect(screen.queryByRole("button", { name: "Edit subtask 1" })).toBeNull();
    expect(screen.queryByRole("button", { name: "More actions for subtask 2" })).toBeNull();
    for (const place of ["3", "4", "5"]) {
      expect(screen.getByRole("button", { name: `Edit subtask ${place}` })).toBeEnabled();
      expect(screen.getByRole("button", { name: `More actions for subtask ${place}` })).toBeInTheDocument();
    }
  });

  it("opens a row as in the plan, with the ref's dependencies as chips", async () => {
    const { user } = await openChange();
    await user.click(screen.getByRole("button", { name: "Edit subtask 5" }));
    expect(screen.getByRole("textbox", { name: "Title of subtask 5" })).toHaveValue("README section");
    expect(screen.getByText("after s3")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Add a dependency" }));
    const items = within(screen.getByRole("menu")).getAllByRole("menuitem");
    expect(items.map((item) => item.textContent)).toEqual(["s1", "s2", "s4"]);
  });

  it("reads the edited change in the footer and in the Change column, and sends the edited plan", async () => {
    const plan = proposal();
    const transport = serve(plan).on("approve_plan", afterApproval([approvedPlan(), plan]));
    const { user } = await openChange(transport);

    await user.click(screen.getByRole("button", { name: "Edit subtask 4" }));
    const model = screen.getByRole("textbox", { name: "Model of subtask 4" });
    await user.clear(model);
    await user.type(model, "claude-sonnet-5-5");
    await user.click(screen.getByRole("button", { name: "Done" }));

    expect(screen.getByText("1 edit, saved as version 5 when you approve")).toBeInTheDocument();
    expect(screen.queryByText("Work this change does not touch keeps running while you decide.")).toBeNull();
    // The Change column follows the edit: s4 is no longer unchanged.
    expect(within(rowOf("s4")).getByRole("cell", { name: "model changed" })).toBeInTheDocument();
    expect(screen.getByText("version 4 · 2 changed · 1 added")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Approve change" }));
    expect(transport.callsTo("approve_plan")).toEqual([
      {
        method: "approve_plan",
        params: {
          orchestration_id: "o1",
          version: 4,
          edited: {
            subtasks: [
              { key: "s1", title: "Export endpoint", brief: firstPlanSubtasks()[0]?.brief, provider: "claude_code", model: "claude-sonnet-5-5", depends_on: [], rerun: false },
              { key: "s2", title: "CSV formatter", brief: firstPlanSubtasks()[1]?.brief, provider: "claude_code", model: "claude-haiku-5-5", depends_on: [], rerun: false },
              { key: "s3", title: "Export button", brief: `${OLD_BRIEF} ${NEW_SENTENCE}`, provider: "claude_code", model: "claude-haiku-5-5", depends_on: ["s1"], rerun: false },
              { key: "s4", title: "Endpoint tests", brief: firstPlanSubtasks()[3]?.brief, provider: "claude_code", model: "claude-sonnet-5-5", depends_on: ["s1", "s3"], rerun: false },
              { key: "s5", title: "README section", brief: 'Document the CSV export in README.md under "Reports".', provider: "claude_code", model: "claude-haiku-5-5", depends_on: ["s3"], rerun: false },
            ],
          },
        },
      },
    ]);
  });

  it("shows a removal the user makes as a removed row, in the same words", async () => {
    const { user } = await openChange();
    await user.click(screen.getByRole("button", { name: "More actions for subtask 3" }));
    await user.click(screen.getByRole("menuitem", { name: "Remove" }));
    const removed = rowOf("s3");
    expect(within(removed).getByRole("cell", { name: /^removed/ })).toBeInTheDocument();
    expect(within(removed).getByText("running now, approving stops it")).toBeInTheDocument();
  });

  it("highlights the new words of a brief as the user types them", async () => {
    const { user } = await openChange();
    await user.click(screen.getByRole("button", { name: "Edit subtask 4" }));
    const brief = screen.getByRole("textbox", { name: "Brief of subtask 4" });
    await user.clear(brief);
    await user.type(brief, "Brand new text");
    await user.click(screen.getByRole("button", { name: "Done" }));
    expect(within(rowOf("s4")).getByText("Brand new text").tagName).toBe("MARK");
    expect(within(rowOf("s4")).getByRole("cell", { name: "brief changed" })).toBeInTheDocument();
  });

  it("will not let an accepted subtask change under the user's hands", async () => {
    // The row has no controls at all, so the rule can only be met by the core's own checks.
    await openChange();
    expect(within(rowOf("s1")).queryAllByRole("button")).toHaveLength(0);
    expect(within(rowOf("s2")).queryAllByRole("button")).toHaveLength(0);
  });
});
