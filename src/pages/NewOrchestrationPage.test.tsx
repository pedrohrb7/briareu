import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent, { type UserEvent } from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import type { RepoPreflight } from "../bindings/RepoPreflight";
import { App } from "../App";
import { createAppStore } from "../lib/appStore";
import { ApiCallError } from "../lib/transport";
import type { FakeTransport } from "../test/fakeTransport";
import { cleanRepository, detail, readyTransport, renderWithStore } from "../test/render";
import { NewOrchestrationPage } from "./NewOrchestrationPage";

const GOAL = "Goal";

/** `/work/app` is a clean repository; any other path has no commits. */
function setup(transport: FakeTransport = readyTransport(), repository: RepoPreflight | null = cleanRepository) {
  transport.on("preflight_repository", (request) => {
    if (request.params.path === "/work/app" && repository !== null) {
      return repository;
    }
    throw new ApiCallError({ code: "repo_no_commits", message: "no commits", fields: [], details: null });
  });
  return renderWithStore(<NewOrchestrationPage preflightDelayMs={0} />, transport);
}

const start = () => screen.getByRole("button", { name: /^Start/ });

async function fillValid(user: UserEvent, repo = "/work/app"): Promise<void> {
  await user.type(screen.getByLabelText(GOAL), "Paginate the API");
  await user.type(screen.getByLabelText("Repository"), repo);
  await user.type(screen.getByLabelText("Title of subtask 1"), "Add paging");
  await user.type(screen.getByLabelText("Brief of subtask 1"), "Add limit and offset to /users");
  await screen.findByText("Repository root");
}

const titles = () =>
  screen
    .getAllByLabelText(/^Title of subtask/)
    .map((input) => (input as HTMLInputElement).value);

async function addSubtasks(user: UserEvent, names: string[]): Promise<void> {
  await user.type(screen.getByLabelText("Title of subtask 1"), names[0] ?? "");
  for (const [offset, name] of names.slice(1).entries()) {
    await user.click(screen.getByRole("button", { name: "Add subtask" }));
    await user.type(screen.getByLabelText(`Title of subtask ${String(offset + 2)}`), name);
  }
}

describe("NewOrchestrationPage: Start", () => {
  it("is disabled until there is a goal, a repository that git accepts, and complete subtasks", async () => {
    const { user } = setup();
    expect(start()).toBeDisabled();
    expect(screen.getByText("Add a goal. Choose a repository that git accepts. Give every subtask a unique title and a brief.")).toBeInTheDocument();

    await user.type(screen.getByLabelText(GOAL), "Paginate the API");
    expect(start()).toBeDisabled();

    await user.type(screen.getByLabelText("Repository"), "/work/app");
    await screen.findByText("Repository root");
    expect(start()).toBeDisabled();

    await user.type(screen.getByLabelText("Title of subtask 1"), "Add paging");
    expect(start()).toBeDisabled();

    await user.type(screen.getByLabelText("Brief of subtask 1"), "Do it");
    expect(start()).toBeEnabled();
    expect(screen.getByText("Ready to start.")).toBeInTheDocument();
  });

  it("goes back to disabled when the repository path changes to one that is refused", async () => {
    const { user } = setup();
    await fillValid(user);
    expect(start()).toBeEnabled();

    await user.type(screen.getByLabelText("Repository"), "2");

    expect(start()).toBeDisabled();
    expect(await screen.findByText(/This repository has no commits yet/)).toBeInTheDocument();
  });

  it("does not start when Enter is pressed in a field", async () => {
    const { user, transport } = setup();
    await fillValid(user);

    await user.type(screen.getByLabelText("Title of subtask 1"), "{Enter}");

    expect(transport.callsTo("create_orchestration")).toHaveLength(0);
  });
});

describe("NewOrchestrationPage: repository", () => {
  it("shows the repository root, HEAD and a clean tree", async () => {
    const { user } = setup();
    await user.type(screen.getByLabelText("Repository"), "/work/app");

    expect(await screen.findByText("/work/app", { selector: "dd" })).toBeInTheDocument();
    expect(screen.getByText("0123456 on main")).toBeInTheDocument();
    expect(screen.getByText("Clean")).toBeInTheDocument();
  });

  it("shows how many files are dirty", async () => {
    const { user } = setup(readyTransport(), {
      ...cleanRepository,
      head_ref: null,
      dirty_count: 3,
      dirty_paths: ["a", "b", "c"],
    });
    await user.type(screen.getByLabelText("Repository"), "/work/app");

    expect(await screen.findByText(/3 uncommitted changes/)).toBeInTheDocument();
    expect(screen.getByText("0123456 (detached)")).toBeInTheDocument();
  });

  it("explains in words why a repository is refused", async () => {
    const { user } = setup();
    await user.type(screen.getByLabelText("Repository"), "/empty");

    const message = await screen.findByText("This repository has no commits yet. Make a first commit, then try again.");
    expect(screen.getByLabelText("Repository")).toHaveAttribute("aria-invalid", "true");
    expect(screen.getByLabelText("Repository")).toHaveAccessibleDescription(message.textContent);
    expect(screen.queryByText("Repository root")).not.toBeInTheDocument();
  });

  it("fills the path from the folder picker and checks it", async () => {
    const transport = readyTransport();
    transport.directory = "/work/app";
    const { user } = setup(transport);

    await user.click(screen.getByRole("button", { name: "Browse..." }));

    expect(screen.getByLabelText("Repository")).toHaveValue("/work/app");
    expect(await screen.findByText("Repository root")).toBeInTheDocument();
  });

  it("keeps the path when the picker is cancelled", async () => {
    const { user } = setup();
    await user.type(screen.getByLabelText("Repository"), "/work/app");
    await user.click(screen.getByRole("button", { name: "Browse..." }));
    expect(screen.getByLabelText("Repository")).toHaveValue("/work/app");
  });

  it("asks for a repository once the field was left empty", async () => {
    const { user } = setup();
    await user.click(screen.getByLabelText("Repository"));
    await user.tab();
    expect(await screen.findByText("Repository must not be empty")).toBeInTheDocument();
  });
});

describe("NewOrchestrationPage: subtasks", () => {
  it("shows a duplicate title next to the second title", async () => {
    const { user } = setup();
    await addSubtasks(user, ["Same", "Same"]);

    const second = screen.getByLabelText("Title of subtask 2");
    expect(second).toHaveAttribute("aria-invalid", "true");
    expect(second).toHaveAccessibleDescription(
      "Title is the same as the title of subtask 1; titles must be unique",
    );
    expect(screen.getByLabelText("Title of subtask 1")).not.toHaveAttribute("aria-invalid");
  });

  it("asks for a unique title and a brief only after the field was left", async () => {
    const { user } = setup();
    expect(screen.queryByText("Title must not be empty")).not.toBeInTheDocument();

    await user.click(screen.getByLabelText("Title of subtask 1"));
    await user.tab();

    expect(screen.getByText("Title must not be empty")).toBeInTheDocument();
    expect(screen.queryByText("Brief must not be empty")).not.toBeInTheDocument();
  });

  it("reorders with the move buttons", async () => {
    const { user } = setup();
    await addSubtasks(user, ["one", "two", "three"]);

    await user.click(screen.getByRole("button", { name: "Move subtask 3 up" }));
    expect(titles()).toEqual(["one", "three", "two"]);

    await user.click(screen.getByRole("button", { name: "Move subtask 1 down" }));
    expect(titles()).toEqual(["three", "one", "two"]);
    expect(screen.getByRole("button", { name: "Move subtask 1 up" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Move subtask 3 down" })).toBeDisabled();
  });

  it("keeps focus on the moved button and announces the move", async () => {
    const { user } = setup();
    await addSubtasks(user, ["one", "two", "three"]);

    const down = screen.getByRole("button", { name: "Move subtask 1 down" });
    await user.click(down);

    expect(screen.getByRole("button", { name: "Move subtask 2 down" })).toHaveFocus();
    expect(screen.getByText("one moved to position 2 of 3")).toBeInTheDocument();
  });

  it("reorders from the keyboard with Alt+Arrow, keeping focus in the field", async () => {
    const { user } = setup();
    await addSubtasks(user, ["one", "two", "three"]);

    screen.getByLabelText("Title of subtask 3").focus();
    await user.keyboard("{Alt>}{ArrowUp}{ArrowUp}{/Alt}");

    expect(titles()).toEqual(["three", "one", "two"]);
    expect(screen.getByLabelText("Title of subtask 1")).toHaveFocus();
    await user.keyboard("{Alt>}{ArrowUp}{/Alt}");
    expect(titles()).toEqual(["three", "one", "two"]);
  });

  it("moves a button with the keyboard too (Enter on the button)", async () => {
    const { user } = setup();
    await addSubtasks(user, ["one", "two"]);

    screen.getByRole("button", { name: "Move subtask 2 up" }).focus();
    await user.keyboard("{Enter}");

    expect(titles()).toEqual(["two", "one"]);
  });

  it("removes a subtask, and asks for one when none is left", async () => {
    const { user } = setup();
    await addSubtasks(user, ["one", "two"]);

    await user.click(screen.getByRole("button", { name: "Remove subtask 1" }));
    expect(titles()).toEqual(["two"]);

    await user.click(screen.getByRole("button", { name: "Remove subtask 1" }));
    expect(screen.queryByLabelText(/^Title of subtask/)).not.toBeInTheDocument();
    expect(screen.getByText("Add at least one subtask.")).toBeInTheDocument();
    expect(start()).toBeDisabled();
  });
});

describe("NewOrchestrationPage: run settings and permissions", () => {
  it("refuses a concurrency outside the limits", async () => {
    const { user } = setup();
    const field = screen.getByLabelText("Workers at once");
    expect(field).toHaveValue(4);

    await user.clear(field);
    await user.type(field, "9");

    expect(screen.getByText("Concurrency must be between 1 and 8")).toBeInTheDocument();
    expect(screen.getByText(/valid settings/)).toBeInTheDocument();
  });

  it("adds and removes allowlist entries, refusing duplicates and bad entries", async () => {
    const { user } = setup();
    const input = screen.getByLabelText("Allowed command");

    await user.type(input, "npm test{Enter}");
    await user.type(input, "cargo test");
    await user.click(screen.getByRole("button", { name: "Add" }));
    const list = screen.getByRole("list", { name: "Allowed commands" });
    expect(within(list).getAllByRole("listitem").map((item) => item.textContent)).toEqual(["npm test", "cargo test"]);
    expect(input).toHaveValue("");

    await user.type(input, "npm test{Enter}");
    expect(screen.getByText("Command is listed more than once")).toBeInTheDocument();
    expect(within(list).getAllByRole("listitem")).toHaveLength(2);

    await user.clear(input);
    await user.type(input, "rm (x){Enter}");
    expect(screen.getByText("Command contains a parenthesis")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Remove npm test" }));
    expect(within(list).getAllByRole("listitem").map((item) => item.textContent)).toEqual(["cargo test"]);
  });

  it("warns about bypassing permissions and sends the opt-in", async () => {
    const transport = readyTransport().on("create_orchestration", detail("o9"));
    const { user } = setup(transport);
    expect(screen.getByText(/run any command and edit any file without asking/)).toBeInTheDocument();
    await fillValid(user);

    await user.click(screen.getByRole("checkbox", { name: "Bypass permissions" }));
    await user.click(start());

    await waitFor(() => {
      expect(transport.callsTo("create_orchestration")).toHaveLength(1);
    });
    expect(transport.callsTo("create_orchestration")[0]).toMatchObject({
      params: { bypass_permissions: true },
    });
  });
});

describe("NewOrchestrationPage: creating", () => {
  it("sends the request and opens the new orchestration", async () => {
    const transport = readyTransport()
      .on("create_orchestration", detail("o9", "Paginate the API"))
      .on("get_orchestration", detail("o9", "Paginate the API"));
    transport.on("preflight_repository", cleanRepository);
    const store = createAppStore(transport);
    store.selectView({ kind: "new" });
    const user = userEvent.setup();
    render(<App store={store} />);

    await user.type(screen.getByLabelText(GOAL), "Paginate the API");
    await user.type(screen.getByLabelText("Repository"), "/work/app");
    await user.type(screen.getByLabelText("Title of subtask 1"), "Add paging");
    await user.type(screen.getByLabelText("Brief of subtask 1"), "Do it");
    await user.type(screen.getByLabelText("Allowed command"), "npm test{Enter}");
    await user.type(screen.getByLabelText(/^Model/), "sonnet");
    await screen.findByText("Repository root");
    await user.click(start());

    expect(await screen.findByRole("heading", { level: 1, name: "Paginate the API" })).toBeInTheDocument();
    expect(store.getState().view).toEqual({ kind: "orchestration", id: "o9" });
    expect(transport.callsTo("create_orchestration")[0]).toEqual({
      method: "create_orchestration",
      params: {
        goal: "Paginate the API",
        repo_path: "/work/app",
        tasks: [{ title: "Add paging", brief: "Do it" }],
        concurrency: 4,
        model: "sonnet",
        allowed_commands: ["npm test"],
        bypass_permissions: false,
        confirm_dirty: false,
      },
    });
  });

  it("shows a submitting state and ignores a second click", async () => {
    let finish: () => void = () => undefined;
    const transport = readyTransport().on(
      "create_orchestration",
      () =>
        new Promise((resolve) => {
          finish = () => {
            resolve(detail("o9"));
          };
        }),
    );
    const { user, store } = setup(transport);
    await fillValid(user);

    await user.click(start());
    const busy = await screen.findByRole("button", { name: "Starting..." });
    expect(busy).toHaveAttribute("aria-busy", "true");
    expect(screen.getByRole("form")).toHaveAttribute("aria-busy", "true");
    expect(screen.getByLabelText(GOAL)).toBeDisabled();

    await user.click(busy);
    expect(transport.callsTo("create_orchestration")).toHaveLength(1);

    finish();
    await waitFor(() => {
      expect(store.getState().view.kind).toBe("orchestration");
    });
  });

  it("shows other failures as an error toast and keeps the form", async () => {
    const transport = readyTransport().on("create_orchestration", () => {
      throw new ApiCallError({ code: "internal", message: "disk is full", fields: [], details: null });
    });
    const { user, store } = setup(transport);
    await fillValid(user);

    await user.click(start());

    const toast = await screen.findByRole("alert");
    expect(toast).toHaveTextContent("The orchestration could not be created.");
    expect(toast).toHaveTextContent("internal: disk is full");
    expect(screen.getByLabelText(GOAL)).toHaveValue("Paginate the API");
    expect(start()).toBeEnabled();
    expect(store.getState().view.kind).not.toBe("orchestration");
  });

  it("shows the core's field errors next to their inputs, and clears one when its field changes", async () => {
    const transport = readyTransport().on("create_orchestration", () => {
      throw new ApiCallError({
        code: "invalid_input",
        message: "invalid input",
        fields: [
          { field: "goal", message: "must be at most 4000 characters" },
          { field: "tasks[0].title", message: "is the same as the title of tasks[1]; titles must be unique" },
          { field: "allowed_commands[0]", message: "contains a control character" },
        ],
        details: null,
      });
    });
    const { user } = setup(transport);
    await user.type(screen.getByLabelText("Allowed command"), "ls{Enter}");
    await fillValid(user);

    await user.click(start());

    expect(await screen.findByLabelText(GOAL)).toHaveAccessibleDescription(expect.stringContaining("Goal must be at most 4000 characters"));
    expect(screen.getByLabelText("Title of subtask 1")).toHaveAccessibleDescription(
      "Title is the same as the title of subtask 2; titles must be unique",
    );
    expect(within(screen.getByRole("list", { name: "Allowed commands" })).getByText("Command contains a control character")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    await user.type(screen.getByLabelText(GOAL), "!");
    expect(screen.getByLabelText(GOAL)).not.toHaveAttribute("aria-invalid");
    expect(screen.getByLabelText("Title of subtask 1")).toHaveAttribute("aria-invalid", "true");
  });

  it("shows a repository refusal from the core next to the repository", async () => {
    const transport = readyTransport().on("create_orchestration", () => {
      throw new ApiCallError({ code: "repo_not_found", message: "no such directory: /work/app", fields: [], details: null });
    });
    const { user } = setup(transport);
    await fillValid(user);

    await user.click(start());

    expect(await screen.findByText("no such directory: /work/app")).toBeInTheDocument();
    expect(screen.getByLabelText("Repository")).toHaveAttribute("aria-invalid", "true");
  });
});

describe("NewOrchestrationPage: uncommitted changes (rule 4)", () => {
  const dirty = { ...cleanRepository, dirty_count: 52, dirty_paths: ["src/a.ts", "README.md"] };

  it("asks before starting on a dirty tree, listing the paths, then creates with confirm_dirty", async () => {
    const transport = readyTransport().on("create_orchestration", detail("o9"));
    const { user, store } = setup(transport, dirty);
    await fillValid(user);

    await user.click(start());

    const dialog = await screen.findByRole("dialog", { name: "Uncommitted changes in the repository" });
    expect(within(dialog).getByText("src/a.ts")).toBeInTheDocument();
    expect(within(dialog).getByText("README.md")).toBeInTheDocument();
    expect(within(dialog).getByText("and 50 more")).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
    expect(transport.callsTo("create_orchestration")).toHaveLength(0);

    await user.click(within(dialog).getByRole("button", { name: "Start anyway" }));

    await waitFor(() => {
      expect(transport.callsTo("create_orchestration")).toHaveLength(1);
    });
    expect(transport.callsTo("create_orchestration")[0]).toMatchObject({ params: { confirm_dirty: true } });
    await waitFor(() => {
      expect(store.getState().view.kind).toBe("orchestration");
    });
  });

  it("creates nothing when the dialog is cancelled or closed with Escape, and gives focus back to Start", async () => {
    const transport = readyTransport().on("create_orchestration", detail("o9"));
    const { user } = setup(transport, dirty);
    await fillValid(user);

    await user.click(start());
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(start()).toHaveFocus();

    await user.click(start());
    await screen.findByRole("dialog");
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(transport.callsTo("create_orchestration")).toHaveLength(0);
  });

  it("also asks when only the core finds the tree dirty, using the paths it sends", async () => {
    const transport = readyTransport().on("create_orchestration", (request) => {
      if (!request.params.confirm_dirty) {
        throw new ApiCallError({
          code: "dirty_tree_unconfirmed",
          message: "uncommitted changes",
          fields: [],
          details: { kind: "dirty_tree", dirty_count: 1, dirty_paths: ["changed-meanwhile.txt"] },
        });
      }
      return detail("o9");
    });
    const { user, store } = setup(transport);
    await fillValid(user);

    await user.click(start());
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("changed-meanwhile.txt")).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Start anyway" }));

    await waitFor(() => {
      expect(store.getState().view.kind).toBe("orchestration");
    });
    expect(transport.callsTo("create_orchestration").map((call) => (call as { params: { confirm_dirty: boolean } }).params.confirm_dirty)).toEqual([false, true]);
  });
});
