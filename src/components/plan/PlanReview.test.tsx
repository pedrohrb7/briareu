import { act, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import type { PlanVersionView } from "../../bindings/PlanVersionView";
import { batch, planSubtask, planVersion, summary } from "../../test/fixtures";
import { mockLayout } from "../../test/layout";
import { afterApproval, detailOf, firstPlan, firstPlanSubtasks, GOAL, openReview, reviewSummary, serveReview } from "../../test/planReview";

let restoreLayout: () => void;
beforeEach(() => {
  restoreLayout = mockLayout({ viewport: 4000, row: 40 });
});
afterEach(() => {
  restoreLayout();
});

const table = () => screen.findByRole("table", { name: "Subtasks of the plan" });

/** The titles of the rows, in order. */
async function titles(): Promise<(string | null | undefined)[]> {
  const rows = within(await table()).getAllByRole("row");
  return rows.slice(1, -1).map((row) => row.querySelectorAll('[role="cell"]')[1]?.firstElementChild?.textContent);
}

/** The row of the subtask with this title. */
async function rowOf(title: string): Promise<HTMLElement> {
  const rows = within(await table()).getAllByRole("row");
  const found = rows.find((row) => row.querySelectorAll('[role="cell"]')[1]?.firstElementChild?.textContent === title);
  if (found === undefined) {
    throw new Error(`no row for ${title}`);
  }
  return found;
}

describe("the plan under review", () => {
  it("fills the main area with the leader's plan, without the views, the composer or its own inbox row", async () => {
    openReview(serveReview({ plans: [firstPlan()] }));
    const heading = await screen.findByRole("heading", { level: 2, name: "The leader's plan" });
    expect(heading).toBeInTheDocument();
    expect(screen.getByText("version 1 · 2 min ago")).toBeInTheDocument();
    expect(screen.getByText("The report already filters with SalesQuery, so the endpoint reuses it.")).toBeInTheDocument();

    expect(screen.queryByRole("navigation", { name: "Views" })).toBeNull();
    expect(screen.queryByRole("form", { name: "Message the leader" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Needs you" })).toBeNull();
    // The header says the same as the stage.
    expect(screen.getByRole("heading", { level: 1, name: GOAL })).toBeInTheDocument();
    expect(screen.getByText("Plan to approve")).toBeInTheDocument();
  });

  it("lists the subtasks with their short model and when they run", async () => {
    openReview(serveReview({ plans: [firstPlan()] }));
    expect(await titles()).toEqual(["Export endpoint", "CSV formatter", "Export button", "Endpoint tests"]);

    const endpoint = await rowOf("Export endpoint");
    expect(within(endpoint).getByText("sonnet-5-5")).toBeInTheDocument();
    expect(within(endpoint).getByRole("cell", { name: "at once" })).toBeInTheDocument();
    // One dependency names the subtask; several give the numbers.
    expect(within(await rowOf("Export button")).getByRole("cell", { name: "after 1 Export endpoint" })).toBeInTheDocument();
    expect(within(await rowOf("Endpoint tests")).getByRole("cell", { name: "after 1, 3" })).toBeInTheDocument();
    for (const place of ["1", "2", "3", "4"]) {
      expect(screen.getByRole("button", { name: `Edit subtask ${place}` })).toBeEnabled();
      expect(screen.getByRole("button", { name: `More actions for subtask ${place}` })).toBeInTheDocument();
    }
  });

  it("shows a subtask without a model as the default", async () => {
    openReview(serveReview({ plans: [firstPlan({}, [planSubtask("s1", { title: "Only one", model: null })])] }));
    expect(within(await rowOf("Only one")).getByText("default")).toBeInTheDocument();
  });

  describe("editing a row", () => {
    it("opens it with the title, brief, model and dependencies, and Done closes it", async () => {
      const { user } = openReview(serveReview({ plans: [firstPlan()] }));
      await user.click(await screen.findByRole("button", { name: "Edit subtask 3" }));

      const title = screen.getByRole("textbox", { name: "Title of subtask 3" });
      expect(title).toHaveValue("Export button");
      expect(title).toHaveFocus();
      expect(screen.getByRole("textbox", { name: "Brief of subtask 3" })).toHaveValue(firstPlanSubtasks()[2]?.brief);
      expect(screen.getByRole("textbox", { name: "Model of subtask 3" })).toHaveValue("claude-haiku-5-5");
      expect(screen.getByText("after 1 Export endpoint")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Add a dependency" })).toBeInTheDocument();
      // Only one row is open.
      expect(screen.queryByRole("textbox", { name: "Title of subtask 1" })).toBeNull();

      await user.click(screen.getByRole("button", { name: "Done" }));
      expect(screen.queryByRole("textbox", { name: "Title of subtask 3" })).toBeNull();
      expect(screen.getByRole("button", { name: "Edit subtask 3" })).toHaveFocus();
    });

    it("counts the edit in the footer, with the version it will be saved as", async () => {
      const { user } = openReview(serveReview({ plans: [firstPlan()] }));
      await user.click(await screen.findByRole("button", { name: "Edit subtask 3" }));
      await user.type(screen.getByRole("textbox", { name: "Title of subtask 3" }), " v2");
      expect(screen.getByText("1 edit, saved as version 2 when you approve")).toBeInTheDocument();

      await user.click(screen.getByRole("button", { name: "More actions for subtask 4" }));
      await user.click(screen.getByRole("menuitem", { name: "Remove" }));
      expect(screen.getByText("2 edits, saved as version 2 when you approve")).toBeInTheDocument();
    });

    it("says nothing about edits when a change is typed back", async () => {
      const { user } = openReview(serveReview({ plans: [firstPlan()] }));
      await user.click(await screen.findByRole("button", { name: "Edit subtask 3" }));
      const title = screen.getByRole("textbox", { name: "Title of subtask 3" });
      await user.type(title, "x");
      await user.type(title, "{Backspace}");
      expect(screen.queryByText(/saved as version/)).toBeNull();
    });

    it("does not approve on Enter", async () => {
      const transport = serveReview({ plans: [firstPlan()] });
      const { user } = openReview(transport);
      await user.click(await screen.findByRole("button", { name: "Edit subtask 3" }));
      await user.type(screen.getByRole("textbox", { name: "Title of subtask 3" }), "{Enter}");
      expect(transport.callsTo("approve_plan")).toHaveLength(0);
    });
  });

  describe("dependencies", () => {
    it("lists the other subtasks, keeps the ones that would close a cycle disabled with the reason, and adds a dependency", async () => {
      const { user } = openReview(serveReview({ plans: [firstPlan()] }));
      await user.click(await screen.findByRole("button", { name: "Edit subtask 1" }));
      await user.click(screen.getByRole("button", { name: "Add a dependency" }));

      const menu = screen.getByRole("menu", { name: "Dependencies of subtask 1" });
      expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
        "2 CSV formatter",
        "3 Export button would create a cycle",
        "4 Endpoint tests would create a cycle",
      ]);
      const cycle = within(menu).getByRole("menuitem", { name: "3 Export button would create a cycle" });
      expect(cycle).toHaveAttribute("aria-disabled", "true");
      await user.click(cycle);
      expect(screen.queryByText("after 3 Export button")).toBeNull();

      // A disabled choice leaves the menu open.
      await user.click(screen.getByRole("menuitem", { name: "2 CSV formatter" }));
      expect(screen.getByText("after 2 CSV formatter")).toBeInTheDocument();
      await user.click(screen.getByRole("button", { name: "Done" }));
      expect(within(await rowOf("Export endpoint")).getByRole("cell", { name: "after 2 CSV formatter" })).toBeInTheDocument();
    });

    it("removes a dependency from its chip", async () => {
      const { user } = openReview(serveReview({ plans: [firstPlan()] }));
      await user.click(await screen.findByRole("button", { name: "Edit subtask 3" }));
      await user.click(screen.getByRole("button", { name: "Remove the dependency on 1 Export endpoint" }));
      expect(screen.queryByText("after 1 Export endpoint")).toBeNull();
      await user.click(screen.getByRole("button", { name: "Done" }));
      expect(within(await rowOf("Export button")).getByRole("cell", { name: "at once" })).toBeInTheDocument();
    });
  });

  describe("adding, removing and reordering", () => {
    it("moves a row down and up with the More menu, and ends have no way past them", async () => {
      const { user } = openReview(serveReview({ plans: [firstPlan()] }));
      await user.click(await screen.findByRole("button", { name: "More actions for subtask 1" }));
      expect(screen.getByRole("menuitem", { name: "Move up" })).toHaveAttribute("aria-disabled", "true");
      await user.click(screen.getByRole("menuitem", { name: "Move down" }));
      expect(await titles()).toEqual(["CSV formatter", "Export endpoint", "Export button", "Endpoint tests"]);
      expect(screen.getByRole("status")).toHaveTextContent("Export endpoint moved to position 2 of 4");
      // The reorder is an edit.
      expect(screen.getByText("1 edit, saved as version 2 when you approve")).toBeInTheDocument();

      await user.click(screen.getByRole("button", { name: "More actions for subtask 2" }));
      await user.click(screen.getByRole("menuitem", { name: "Move up" }));
      expect(await titles()).toEqual(["Export endpoint", "CSV formatter", "Export button", "Endpoint tests"]);
      expect(screen.queryByText(/saved as version/)).toBeNull();
    });

    it("removes a row, and the dependencies on it with it", async () => {
      const { user } = openReview(serveReview({ plans: [firstPlan()] }));
      await user.click(await screen.findByRole("button", { name: "More actions for subtask 1" }));
      await user.click(screen.getByRole("menuitem", { name: "Remove" }));
      expect(await titles()).toEqual(["CSV formatter", "Export button", "Endpoint tests"]);
      expect(screen.getByRole("status")).toHaveTextContent("Export endpoint removed");
      // The old subtask 4 depended on 1 and 3; it now depends on the third row's new number only.
      expect(within(await rowOf("Endpoint tests")).getByRole("cell", { name: "after 2 Export button" })).toBeInTheDocument();
      expect(within(await rowOf("Export button")).getByRole("cell", { name: "at once" })).toBeInTheDocument();
    });

    it("adds a row in edit mode, and approval waits for its title and brief", async () => {
      const { user } = openReview(serveReview({ plans: [firstPlan()] }));
      await user.click(await screen.findByRole("button", { name: "+ Add subtask" }));
      const title = screen.getByRole("textbox", { name: "Title of subtask 5" });
      expect(title).toHaveFocus();
      expect(screen.getByRole("textbox", { name: "Brief of subtask 5" })).toHaveValue("");

      const approve = screen.getByRole("button", { name: "Approve plan" });
      expect(approve).toBeDisabled();
      expect(approve).toHaveAccessibleDescription("Fix 2 problems to approve.");
      // A blank row is not flagged before the user has been in its fields.
      expect(screen.queryByText("must not be empty")).toBeNull();

      await user.type(title, "Docs");
      await user.type(screen.getByRole("textbox", { name: "Brief of subtask 5" }), "Document the export.");
      expect(approve).toBeEnabled();
      expect(screen.getByText("1 edit, saved as version 2 when you approve")).toBeInTheDocument();
    });
  });

  describe("validation", () => {
    it("flags a duplicate title on the row and keeps Approve disabled with the reason", async () => {
      const { user } = openReview(serveReview({ plans: [firstPlan()] }));
      await user.click(await screen.findByRole("button", { name: "Edit subtask 2" }));
      const title = screen.getByRole("textbox", { name: "Title of subtask 2" });
      await user.clear(title);
      await user.type(title, "Export endpoint");
      expect(title).toBeInvalid();
      expect(screen.getByText(/the same as the title of subtasks\[0\]/)).toBeInTheDocument();

      const approve = screen.getByRole("button", { name: "Approve plan" });
      expect(approve).toBeDisabled();
      expect(approve).toHaveAccessibleDescription("Fix 1 problem to approve.");
      expect(screen.getByText("Fix 1 problem to approve.")).toBeInTheDocument();

      await user.click(screen.getByRole("button", { name: "Done" }));
      // A closed row keeps its problem in view.
      expect(screen.getAllByText(/titles must be unique/)).not.toHaveLength(0);
    });

    it("needs at least one subtask", async () => {
      const { user } = openReview(serveReview({ plans: [firstPlan({}, [planSubtask("s1", { title: "Only" })])] }));
      await user.click(await screen.findByRole("button", { name: "More actions for subtask 1" }));
      await user.click(screen.getByRole("menuitem", { name: "Remove" }));
      const approve = screen.getByRole("button", { name: "Approve plan" });
      expect(approve).toBeDisabled();
      expect(approve).toHaveAccessibleDescription("Add a subtask to approve.");
    });

    it("does not second-guess the leader's own plan", async () => {
      openReview(serveReview({ plans: [firstPlan()] }));
      expect(await screen.findByRole("button", { name: "Approve plan" })).toBeEnabled();
    });
  });

  describe("approving", () => {
    it("sends the version alone when nothing was edited, and goes back to the orchestration view", async () => {
      const plan = firstPlan();
      const transport = serveReview({ plans: [plan] }).on("approve_plan", afterApproval([plan]));
      const { user } = openReview(transport);
      await user.click(await screen.findByRole("button", { name: "Approve plan" }));

      expect(transport.callsTo("approve_plan")).toEqual([{ method: "approve_plan", params: { orchestration_id: "o1", version: 1 } }]);
      expect(await screen.findByRole("navigation", { name: "Views" })).toBeInTheDocument();
      expect(screen.queryByRole("heading", { name: "The leader's plan" })).toBeNull();
    });

    it("sends the edited plan, exactly as the rows read", async () => {
      const plan = firstPlan();
      const transport = serveReview({ plans: [plan] }).on("approve_plan", afterApproval([plan]));
      const { user } = openReview(transport);

      await user.click(await screen.findByRole("button", { name: "Edit subtask 3" }));
      const title = screen.getByRole("textbox", { name: "Title of subtask 3" });
      await user.clear(title);
      await user.type(title, "Export button v2");
      const model = screen.getByRole("textbox", { name: "Model of subtask 3" });
      await user.clear(model);
      await user.click(screen.getByRole("button", { name: "Done" }));
      await user.click(screen.getByRole("button", { name: "More actions for subtask 2" }));
      await user.click(screen.getByRole("menuitem", { name: "Remove" }));
      await user.click(screen.getByRole("button", { name: "Approve plan" }));

      const [sent] = transport.callsTo("approve_plan");
      expect(sent).toEqual({
        method: "approve_plan",
        params: {
          orchestration_id: "o1",
          version: 1,
          edited: {
            subtasks: [
              { key: "s1", title: "Export endpoint", brief: firstPlanSubtasks()[0]?.brief, provider: "claude_code", model: "claude-sonnet-5-5", depends_on: [], rerun: false },
              { key: "s3", title: "Export button v2", brief: firstPlanSubtasks()[2]?.brief, provider: "claude_code", model: null, depends_on: ["s1"], rerun: false },
              { key: "s4", title: "Endpoint tests", brief: firstPlanSubtasks()[3]?.brief, provider: "claude_code", model: "claude-haiku-5-5", depends_on: ["s1", "s3"], rerun: false },
            ],
          },
        },
      });
    });

    it("sends a row the user added with a key of its own", async () => {
      const plan = firstPlan({}, [planSubtask("s1", { title: "One" })]);
      const transport = serveReview({ plans: [plan] }).on("approve_plan", afterApproval([plan]));
      const { user } = openReview(transport);
      await user.click(await screen.findByRole("button", { name: "+ Add subtask" }));
      await user.type(screen.getByRole("textbox", { name: "Title of subtask 2" }), " Two ");
      await user.type(screen.getByRole("textbox", { name: "Brief of subtask 2" }), "Do two.");
      await user.click(screen.getByRole("button", { name: "Add a dependency" }));
      await user.click(screen.getByRole("menuitem", { name: "1 One" }));
      await user.click(screen.getByRole("button", { name: "Approve plan" }));

      const sent = transport.callsTo("approve_plan")[0];
      expect(sent).toMatchObject({
        params: {
          edited: {
            subtasks: [
              { key: "s1", title: "One" },
              { key: "new-1", title: "Two", brief: "Do two.", provider: "claude_code", model: null, depends_on: ["s1"], rerun: false },
            ],
          },
        },
      });
    });

    it("shows what the core refused on the rows it names, and waits for an edit", async () => {
      const transport = serveReview({ plans: [firstPlan()] }).fail("approve_plan", {
        code: "invalid_input",
        message: "the plan is not acceptable",
        fields: [
          { field: "subtasks[1].brief", message: "must not be empty according to the core" },
          { field: "subtasks", message: "the core does not accept this plan" },
        ],
      });
      const { user } = openReview(transport);
      await user.click(await screen.findByRole("button", { name: "Edit subtask 3" }));
      await user.type(screen.getByRole("textbox", { name: "Title of subtask 3" }), "!");
      await user.click(screen.getByRole("button", { name: "Done" }));
      await user.click(screen.getByRole("button", { name: "Approve plan" }));

      expect(await within(await rowOf("CSV formatter")).findByText("must not be empty according to the core")).toBeInTheDocument();
      expect(screen.getByText("the core does not accept this plan")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Approve plan" })).toBeDisabled();

      await user.click(screen.getByRole("button", { name: "Edit subtask 3" }));
      await user.type(screen.getByRole("textbox", { name: "Title of subtask 3" }), "?");
      expect(screen.getByRole("button", { name: "Approve plan" })).toBeEnabled();
      expect(screen.queryByText("the core does not accept this plan")).toBeNull();
    });

    it("tells in a toast when the approval fails for another reason", async () => {
      const transport = serveReview({ plans: [firstPlan()] }).fail("approve_plan", { code: "conflict", message: "the plan changed" });
      const { user } = openReview(transport);
      await user.click(await screen.findByRole("button", { name: "Approve plan" }));
      const alert = await screen.findByRole("alert");
      expect(alert).toHaveTextContent("Could not approve the plan.");
      expect(alert).toHaveTextContent("the plan changed");
      expect(screen.getByRole("button", { name: "Approve plan" })).toBeEnabled();
    });

    it("does not send twice while the approval is on its way", async () => {
      const plan = firstPlan();
      let release: () => void = () => undefined;
      const gate = new Promise<void>((resolve) => {
        release = resolve;
      });
      const transport = serveReview({ plans: [plan] }).on("approve_plan", async () => {
        await gate;
        return afterApproval([plan]);
      });
      const { user } = openReview(transport);
      const approve = await screen.findByRole("button", { name: "Approve plan" });
      await user.click(approve);
      await user.click(approve);
      expect(transport.callsTo("approve_plan")).toHaveLength(1);
      expect(approve).toHaveAttribute("aria-busy", "true");
      release();
      await screen.findByRole("navigation", { name: "Views" });
    });
  });

  describe("feedback", () => {
    it("asks for the text, sends it with Ctrl+Enter and goes back to the orchestration view", async () => {
      const plan = firstPlan();
      const rejected = detailOf({
        summary: reviewSummary({ stage: "planning", last_event_id: 90, needs_user: { plan_version: null, questions: [], review: null, leader_action: null, notices: 0 } }),
        plans: [{ ...plan, status: "rejected", feedback: "Split the endpoint", last_event_id: 90 }],
      });
      const transport = serveReview({ plans: [plan] }).on("reject_plan", rejected);
      const { user } = openReview(transport);

      await user.click(await screen.findByRole("button", { name: "Send feedback" }));
      const dialog = screen.getByRole("dialog", { name: "Send feedback to the leader" });
      await user.click(within(dialog).getByRole("button", { name: "Send feedback" }));
      expect(within(dialog).getByText("Write what the leader should change.")).toBeInTheDocument();
      expect(transport.callsTo("reject_plan")).toHaveLength(0);

      await user.type(within(dialog).getByRole("textbox", { name: "Feedback" }), "Split the endpoint{Control>}{Enter}{/Control}");
      expect(transport.callsTo("reject_plan")).toEqual([
        { method: "reject_plan", params: { orchestration_id: "o1", version: 1, feedback: "Split the endpoint" } },
      ]);
      await waitFor(() => {
        expect(screen.queryByRole("dialog")).toBeNull();
      });
      expect(await screen.findByRole("navigation", { name: "Views" })).toBeInTheDocument();
    });

    it("keeps the text when the dialog is closed, and shows why a send failed", async () => {
      const transport = serveReview({ plans: [firstPlan()] }).fail("reject_plan", { code: "internal", message: "database is locked" });
      const { user } = openReview(transport);
      await user.click(await screen.findByRole("button", { name: "Send feedback" }));
      await user.type(screen.getByRole("textbox", { name: "Feedback" }), "Fewer subtasks");
      await user.click(screen.getByRole("button", { name: "Cancel" }));
      expect(screen.queryByRole("dialog")).toBeNull();

      await user.click(screen.getByRole("button", { name: "Send feedback" }));
      expect(screen.getByRole("textbox", { name: "Feedback" })).toHaveValue("Fewer subtasks");
      await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Send feedback" }));
      expect(await screen.findByText(/Could not send the feedback\. database is locked/)).toBeInTheDocument();
      expect(screen.getByRole("dialog")).toBeInTheDocument();
    });
  });

  it("cancels the orchestration after the same confirmation as the header's menu", async () => {
    const cancelled = detailOf({ summary: reviewSummary({ stage: "cancelled", state: "finished", last_event_id: 90, needs_user: { plan_version: null, questions: [], review: null, leader_action: null, notices: 0 } }), plans: [firstPlan({ status: "superseded" })] });
    const transport = serveReview({ plans: [firstPlan()] }).on("cancel_orchestration", cancelled);
    const { user } = openReview(transport);
    await user.click(await screen.findByRole("button", { name: "Cancel orchestration" }));
    const dialog = screen.getByRole("dialog", { name: `Cancel "${GOAL}"?` });
    await user.click(within(dialog).getByRole("button", { name: "Keep going" }));
    expect(transport.callsTo("cancel_orchestration")).toHaveLength(0);

    await user.click(screen.getByRole("button", { name: "Cancel orchestration" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel orchestration" }));
    await waitFor(() => {
      expect(transport.callsTo("cancel_orchestration")).toEqual([{ method: "cancel_orchestration", params: { orchestration_id: "o1" } }]);
    });
  });

  describe("whole briefs", () => {
    it("holds editing until the whole plan is loaded, and sends the whole brief back", async () => {
      const cut = firstPlanSubtasks().map((subtask, index) => (index === 0 ? { ...subtask, brief: "Add GET /api/reports", brief_truncated: true } : subtask));
      const plan = firstPlan({}, cut);
      const whole = firstPlan({}, firstPlanSubtasks());
      let release: () => void = () => undefined;
      const gate = new Promise<void>((resolve) => {
        release = resolve;
      });
      const transport = serveReview({ plans: [plan] })
        .on("get_plan_version", async () => {
          await gate;
          return whole;
        })
        .on("approve_plan", afterApproval([plan]));
      const { user } = openReview(transport);

      expect(await screen.findByText("Loading the whole briefs...")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Edit subtask 1" })).toBeDisabled();
      expect(screen.getByRole("button", { name: "+ Add subtask" })).toBeDisabled();
      expect(transport.callsTo("get_plan_version")).toEqual([{ method: "get_plan_version", params: { orchestration_id: "o1", version: 1 } }]);

      act(() => {
        release();
      });
      await waitFor(() => {
        expect(screen.getByRole("button", { name: "Edit subtask 2" })).toBeEnabled();
      });
      await user.click(screen.getByRole("button", { name: "Edit subtask 2" }));
      await user.type(screen.getByRole("textbox", { name: "Title of subtask 2" }), "!");
      await user.click(screen.getByRole("button", { name: "Approve plan" }));
      const edited = (transport.callsTo("approve_plan")[0] as { params: { edited: { subtasks: { brief: string }[] } } }).params.edited;
      expect(edited.subtasks[0]?.brief).toBe(firstPlanSubtasks()[0]?.brief);
    });

    it("says when the whole briefs could not be loaded, and tries again", async () => {
      const cut = firstPlanSubtasks().map((subtask, index) => (index === 0 ? { ...subtask, brief_truncated: true } : subtask));
      const transport = serveReview({ plans: [firstPlan({}, cut)] }).fail("get_plan_version", { code: "internal", message: "no" });
      const { user } = openReview(transport);
      expect(await screen.findByText("Could not load the whole briefs. Editing waits for them.")).toBeInTheDocument();

      transport.on("get_plan_version", firstPlan());
      await user.click(screen.getByRole("button", { name: "Try again" }));
      await waitFor(() => {
        expect(screen.getByRole("button", { name: "Edit subtask 1" })).toBeEnabled();
      });
    });
  });

  describe("stepping away", () => {
    it("leaves the plan for the board, offers it again in Needs you, and keeps the edits", async () => {
      const { user } = openReview(serveReview({ plans: [firstPlan()] }));
      await user.click(await screen.findByRole("button", { name: "Edit subtask 3" }));
      await user.type(screen.getByRole("textbox", { name: "Title of subtask 3" }), " v2");

      await user.click(screen.getByRole("button", { name: "Back to the board" }));
      expect(screen.queryByRole("heading", { name: "The leader's plan" })).toBeNull();
      const needs = screen.getByRole("region", { name: "Needs you" });
      expect(needs).toHaveTextContent("Plan to approve");
      expect(screen.getByRole("navigation", { name: "Views" })).toBeInTheDocument();

      await user.click(within(needs).getByRole("button", { name: "Review" }));
      expect(await screen.findByRole("heading", { name: "The leader's plan" })).toBeInTheDocument();
      expect(screen.getByText("1 edit, saved as version 2 when you approve")).toBeInTheDocument();
      expect(screen.queryByRole("region", { name: "Needs you" })).toBeNull();
    });

    it("also leaves for Activity from the header's icon", async () => {
      const { user } = openReview(serveReview({ plans: [firstPlan()] }));
      await user.click(await screen.findByRole("button", { name: "Leader activity" }));
      expect(await screen.findByRole("region", { name: "Activity, newest first" })).toBeInTheDocument();
      expect(screen.queryByRole("heading", { name: "The leader's plan" })).toBeNull();
    });
  });

  describe("a newer version while the user edits", () => {
    function newerVersion(): PlanVersionView {
      return planVersion("o1", 2, [planSubtask("s1", { title: "Fresh start" })], {
        based_on: null,
        created_at: Date.now(),
        rationale: "A smaller plan.",
        last_event_id: 60,
      });
    }

    async function push(transport: ReturnType<typeof serveReview>): Promise<void> {
      act(() => {
        transport.lastSubscription.push({
          type: "batch",
          ...batch({
            cursor: 70,
            orchestrations: [reviewSummary({ last_event_id: 60, needs_user: { plan_version: 2, questions: [], review: null, leader_action: null, notices: 0 } })],
            plans: [{ ...firstPlan({ status: "superseded" }), last_event_id: 60 }, newerVersion()],
          }),
        });
      });
      await screen.findByText("A smaller plan.");
    }

    it("replaces the form after saying so, naming the edits that were dropped", async () => {
      const transport = serveReview({ plans: [firstPlan()] });
      const { user } = openReview(transport);
      await user.click(await screen.findByRole("button", { name: "Edit subtask 3" }));
      await user.type(screen.getByRole("textbox", { name: "Title of subtask 3" }), " v2");

      await push(transport);
      expect(screen.getByText("The leader sent version 2 while you were editing version 1. Your edits to version 1 were dropped.")).toBeInTheDocument();
      expect(await titles()).toEqual(["Fresh start"]);
      expect(screen.queryByRole("textbox", { name: "Title of subtask 3" })).toBeNull();
      expect(screen.queryByText(/saved as version/)).toBeNull();
      expect(screen.getByText(/^version 2/)).toBeInTheDocument();

      await user.click(screen.getByRole("button", { name: "Dismiss" }));
      expect(screen.queryByText(/The leader sent version 2/)).toBeNull();
    });

    it("shows the new version without a notice when nothing of the user's was lost", async () => {
      const transport = serveReview({ plans: [firstPlan()] });
      openReview(transport);
      await screen.findByRole("heading", { name: "The leader's plan" });
      await push(transport);
      expect(screen.queryByText(/The leader sent version 2/)).toBeNull();
    });

    it("leaves no notice after the user sent feedback on an edited version from here", async () => {
      // The race seen with a fast leader: the rejection's answer already holds the next version,
      // so the pending version goes from 1 to 2 in one step.
      const answered = detailOf({
        summary: reviewSummary({ last_event_id: 60, needs_user: { plan_version: 2, questions: [], review: null, leader_action: null, notices: 0 } }),
        plans: [{ ...firstPlan(), status: "rejected", feedback: "Smaller, please.", last_event_id: 55 }, newerVersion()],
      });
      const transport = serveReview({ plans: [firstPlan()] }).on("reject_plan", answered);
      const { user } = openReview(transport);
      await user.click(await screen.findByRole("button", { name: "Edit subtask 3" }));
      await user.type(screen.getByRole("textbox", { name: "Title of subtask 3" }), " v2");
      await user.click(screen.getByRole("button", { name: "Send feedback" }));
      await user.type(screen.getByRole("textbox", { name: "Feedback" }), "Smaller, please.");
      await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Send feedback" }));

      expect(await screen.findByText("A smaller plan.")).toBeInTheDocument();
      expect(screen.queryByText(/The leader sent version 2/)).toBeNull();
    });
  });

  describe("a paused leader", () => {
    it("says the leader wakes up when the user decides", async () => {
      const dormant = reviewSummary();
      dormant.leader = dormant.leader === null ? null : { ...dormant.leader, state: "dormant" };
      openReview(serveReview({ summary: dormant, plans: [firstPlan()] }));
      expect(await screen.findByText("The leader is paused and wakes up when you approve or send feedback.")).toBeInTheDocument();
    });

    it("says nothing while the leader is awake", async () => {
      openReview(serveReview({ plans: [firstPlan()] }));
      await screen.findByRole("heading", { name: "The leader's plan" });
      expect(screen.queryByText(/paused/)).toBeNull();
    });
  });

  it("shows the first plan again after the leader answers feedback with another", async () => {
    const rejected = firstPlan({ status: "rejected", feedback: "Fewer subtasks", decided_at: Date.now() - 4 * 60_000 });
    const second = planVersion("o1", 2, [planSubtask("s1", { title: "Just one" })], { based_on: null, created_at: Date.now(), rationale: "One is enough." });
    const head = summary("o1", { ...reviewSummary(), needs_user: { plan_version: 2, questions: [], review: null, leader_action: null, notices: 0 } });
    const { user } = openReview(serveReview({ summary: head, plans: [rejected, second] }));
    expect(await screen.findByText("One is enough.")).toBeInTheDocument();
    expect(screen.getByText("You, 4 min ago:")).toBeInTheDocument();
    expect(screen.getByText("Fewer subtasks")).toBeInTheDocument();
    // Stepping away from version 2 does not hide a version 3 that comes later.
    await user.click(screen.getByRole("button", { name: "Back to the board" }));
    expect(screen.queryByText("One is enough.")).toBeNull();
  });
});
