import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent, { type UserEvent } from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import type { AppInfo } from "../bindings/AppInfo";
import type { RepoPreflight } from "../bindings/RepoPreflight";
import { App } from "../App";
import { createAppStore } from "../lib/appStore";
import { ApiCallError } from "../lib/transport";
import type { FakeTransport } from "../test/fakeTransport";
import { appInfo } from "../test/fixtures";
import { cleanRepository, detail, readyTransport, renderWithStore } from "../test/render";
import { NewOrchestrationPage } from "./NewOrchestrationPage";

interface Options {
  transport?: FakeTransport;
  /** What the preflight finds at `/work/app`; null means every path is refused. */
  repository?: RepoPreflight | null;
  info?: AppInfo;
}

/** `/work/app` is a clean repository; any other path has no commits. */
function prepare({ transport = readyTransport(), repository = cleanRepository, info = appInfo() }: Options): FakeTransport {
  transport.on("app_info", info);
  return transport.on("preflight_repository", (request) => {
    if (request.params.path === "/work/app" && repository !== null) {
      return repository;
    }
    throw new ApiCallError({ code: "repo_no_commits", message: "no commits", fields: [], details: null });
  });
}

/** The form in its default state, with a leader. */
async function setup(options: Options = {}) {
  const rendered = renderWithStore(<NewOrchestrationPage preflightDelayMs={0} />, prepare(options));
  // The leader list arrives with app_info.
  await screen.findAllByRole("option");
  return rendered;
}

/** The form after choosing "Me". */
async function setupManual(options: Options = {}) {
  const rendered = await setup(options);
  await rendered.user.click(screen.getByRole("button", { name: /^Me/ }));
  return rendered;
}

const start = () => screen.getByRole("button", { name: /^Start/ });
const GOAL = "Goal";
const NAME = "Name";

async function fillLeader(user: UserEvent, repo = "/work/app"): Promise<void> {
  await user.type(screen.getByLabelText(GOAL), "Paginate the API");
  await user.type(screen.getByLabelText("Repository"), repo);
  await screen.findByText(/clean working tree|uncommitted|detached/);
}

async function fillValid(user: UserEvent, repo = "/work/app"): Promise<void> {
  await user.type(screen.getByLabelText(NAME), "Paginate the API");
  await user.type(screen.getByLabelText("Repository"), repo);
  await user.type(screen.getByLabelText("Title of subtask 1"), "Add paging");
  await user.type(screen.getByLabelText("Brief of subtask 1"), "Add limit and offset to /users");
  await waitFor(() => {
    expect(start()).toBeEnabled();
  });
}

const titles = () =>
  screen
    .getAllByLabelText(/^Title of subtask/)
    .map((input) => (input as HTMLInputElement).value);

async function addSubtasks(user: UserEvent, names: string[]): Promise<void> {
  await user.type(screen.getByLabelText("Title of subtask 1"), names[0] ?? "");
  for (const [offset, name] of names.slice(1).entries()) {
    await user.click(screen.getByRole("button", { name: "+ Add subtask" }));
    await user.type(screen.getByLabelText(`Title of subtask ${String(offset + 2)}`), name);
  }
}

async function addCommand(user: UserEvent, command: string): Promise<void> {
  const open = screen.queryByLabelText("New command");
  if (open === null) {
    await user.click(screen.getByRole("button", { name: "+ Add" }));
  }
  await user.type(screen.getByLabelText("New command"), `${command}{Enter}`);
}


describe("NewOrchestrationPage: who splits the work", () => {
  it("starts with a leader and offers the other choice as a tile", async () => {
    await setup();
    expect(screen.getByRole("button", { name: /^A leader agent/ })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: /^Me/ })).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByLabelText(GOAL)).toBeInTheDocument();
    expect(screen.queryByLabelText(/^Title of subtask/)).not.toBeInTheDocument();
    expect(screen.getByText("The leader reads the repository first")).toBeInTheDocument();
    expect(start()).toHaveTextContent("Start");
  });

  it("switches to the manual form and back, keeping what was typed in each", async () => {
    const { user } = await setup();
    await user.type(screen.getByLabelText(GOAL), "A goal");

    await user.click(screen.getByRole("button", { name: /^Me/ }));
    expect(screen.queryByLabelText(GOAL)).not.toBeInTheDocument();
    expect(screen.getByLabelText("Title of subtask 1")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Cancel" })).toBeInTheDocument();
    expect(start()).toHaveTextContent("Start 1 worker");

    await user.click(screen.getByRole("button", { name: /^A leader agent/ }));
    expect(screen.getByLabelText(GOAL)).toHaveValue("A goal");
  });

  it("follows the mode of the view while the form is open", async () => {
    const { user, store } = await setup();
    await user.type(screen.getByLabelText(GOAL), "A goal");

    act(() => {
      store.selectView({ kind: "new", mode: "manual" });
    });
    expect(screen.getByLabelText("Title of subtask 1")).toBeInTheDocument();

    // The sidebar's "New" asks for the leader form again, from the manual one.
    act(() => {
      store.selectView({ kind: "new" });
    });
    expect(screen.getByLabelText(GOAL)).toHaveValue("A goal");
  });

  it("goes back to the leader form with Cancel", async () => {
    const { user } = await setupManual();
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByLabelText(GOAL)).toBeInTheDocument();
  });
});

describe("NewOrchestrationPage: the leader", () => {
  it("lists the CLIs, with one that is not installed disabled and saying why", async () => {
    await setup();
    const list = screen.getByLabelText("Leader");
    expect(within(list).getByRole("option", { name: "Claude Code" })).toBeEnabled();
    expect(within(list).getByRole("option", { name: "Codex (not found)" })).toBeDisabled();
    expect(list).toHaveValue("claude_code");
  });

  it("says when a CLI cannot use Orquestra's tools", async () => {
    await setup({
      info: appInfo({
        leaders: [{ provider: "claude_code", label: "Claude Code", installed: true, supports_tools: false }],
      }),
    });
    expect(screen.getByRole("option", { name: "Claude Code (cannot use Orquestra's tools)" })).toBeDisabled();
    expect(screen.getByText("Claude Code cannot use Orquestra's tools, so it cannot lead.")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Check again" })).toBeNull();
  });

  it("says on screen that the leader CLI was not found, and finds it after Check again", async () => {
    const missing = { provider: "claude_code", label: "Claude Code", installed: false, supports_tools: true };
    const { user, transport } = await setup({ info: appInfo({ leaders: [missing] }) });
    expect(screen.getByText("Claude Code not found. Install it, then check again.")).toBeVisible();
    await fillLeader(user);
    expect(start()).toBeDisabled();

    // The user installs it; the core looks for it again on the next app_info.
    transport.on("app_info", appInfo({ leaders: [{ ...missing, installed: true }] }));
    await user.click(screen.getByRole("button", { name: "Check again" }));
    await waitFor(() => {
      expect(screen.queryByText(/then check again/)).toBeNull();
    });
    expect(transport.callsTo("app_info")).toHaveLength(2);
    expect(start()).toBeEnabled();
  });

  it("keeps the line and says so when looking again fails", async () => {
    const missing = { provider: "claude_code", label: "Claude Code", installed: false, supports_tools: true };
    const { user, transport } = await setup({ info: appInfo({ leaders: [missing] }) });
    transport.fail("app_info", { code: "internal", message: "the core is busy" });
    await user.click(screen.getByRole("button", { name: "Check again" }));
    expect(await screen.findByText("Could not check for the leader CLI.")).toBeVisible();
    expect(screen.getByText("Claude Code not found. Install it, then check again.")).toBeVisible();
  });

  it("draws no line when the leader can lead", async () => {
    await setup();
    expect(screen.queryByText(/then check again|so it cannot lead/)).toBeNull();
  });

  it("prefills the leader and its model from the previous orchestration with a leader", async () => {
    await setup({ info: appInfo({ last_leader: { provider: "claude_code", model: "claude-opus-5-5" } }) });
    expect(screen.getByLabelText("Leader")).toHaveValue("claude_code");
    expect(screen.getByLabelText("Model")).toHaveValue("claude-opus-5-5");
  });

  it("leaves the model empty before any previous orchestration, and keeps what the user types", async () => {
    const { user } = await setup();
    const model = screen.getByLabelText("Model");
    expect(model).toHaveValue("");
    await user.type(model, "sonnet");
    expect(model).toHaveValue("sonnet");
  });

  it("does not start when no installed CLI can lead", async () => {
    const { user } = await setup({
      info: appInfo({
        leaders: [{ provider: "codex", label: "Codex", installed: false, supports_tools: false }],
      }),
    });
    await fillLeader(user);
    expect(start()).toBeDisabled();
    expect(start()).toHaveAccessibleDescription(expect.stringContaining("Choose a leader that is installed."));
  });

  it("is disabled until there is a goal and a repository that git accepts", async () => {
    const { user } = await setup();
    expect(start()).toBeDisabled();
    expect(start()).toHaveAccessibleDescription("Add a goal. Choose a repository that git accepts.");

    await user.type(screen.getByLabelText(GOAL), "Paginate the API");
    expect(start()).toBeDisabled();

    await user.type(screen.getByLabelText("Repository"), "/work/app");
    expect(await screen.findByText("main, clean working tree")).toBeInTheDocument();
    expect(start()).toBeEnabled();
    expect(start()).toHaveAccessibleDescription("Ready to start.");
  });

  it("shows how the check found the tree: dirty, detached", async () => {
    const { user } = await setup({
      repository: { ...cleanRepository, head_ref: null, dirty_count: 3, dirty_paths: ["a", "b", "c"] },
    });
    await user.type(screen.getByLabelText("Repository"), "/work/app");
    expect(await screen.findByText("detached at 0123456, 3 uncommitted changes")).toBeInTheDocument();
  });

  it("explains in words why a repository is refused, and fills the path from the picker", async () => {
    const transport = readyTransport();
    transport.directory = "/work/app";
    const { user } = await setup({ transport });
    await user.type(screen.getByLabelText("Repository"), "/empty");
    const message = await screen.findByText("This repository has no commits yet. Make a first commit, then try again.");
    expect(screen.getByLabelText("Repository")).toHaveAttribute("aria-invalid", "true");
    expect(screen.getByLabelText("Repository")).toHaveAccessibleDescription(message.textContent);

    await user.clear(screen.getByLabelText("Repository"));
    await user.click(screen.getByRole("button", { name: "Browse" }));
    expect(screen.getByLabelText("Repository")).toHaveValue("/work/app");
    expect(await screen.findByText("main, clean working tree")).toBeInTheDocument();
  });

  it("asks for a goal and a repository once the fields were left empty", async () => {
    const { user } = await setup();
    await user.click(screen.getByLabelText(GOAL));
    await user.tab();
    expect(await screen.findByText("Goal must not be empty")).toBeInTheDocument();
    await user.click(screen.getByLabelText("Repository"));
    await user.tab();
    expect(await screen.findByText("Repository must not be empty")).toBeInTheDocument();
  });

  it("refuses a parallel limit outside the limits", async () => {
    const { user } = await setup();
    const field = screen.getByLabelText("Parallel");
    expect(field).toHaveValue("4");

    await user.clear(field);
    await user.type(field, "9");

    expect(screen.getByText("Parallel must be between 1 and 8")).toBeInTheDocument();
    expect(start()).toHaveAccessibleDescription(expect.stringContaining("Fix the invalid settings."));
  });

  it("refuses a model that is too long", async () => {
    const { user } = await setup();
    await user.click(screen.getByLabelText("Model"));
    await user.paste("x".repeat(201));
    expect(screen.getByText("Model must be at most 200 characters")).toBeInTheDocument();
  });

  it("sends the leader request and opens the new orchestration", async () => {
    const transport = prepare({ info: appInfo({ last_leader: { provider: "claude_code", model: "claude-opus-5-5" } }) })
      .on("create_leader_orchestration", detail("o9", "Paginate the API"))
      .on("get_orchestration", detail("o9", "Paginate the API"));
    const store = createAppStore(transport);
    store.selectView({ kind: "new" });
    const user = userEvent.setup();
    render(<App store={store} />);
    await screen.findByRole("option", { name: "Claude Code" });

    await user.type(screen.getByLabelText(GOAL), "Paginate the API");
    await user.type(screen.getByLabelText("Repository"), "/work/app");
    await addCommand(user, "npm test");
    await user.click(screen.getByRole("switch", { name: "Let workers skip permission prompts" }));
    await screen.findByText("main, clean working tree");
    await user.click(start());

    expect(await screen.findByRole("heading", { level: 1, name: "Paginate the API" })).toBeInTheDocument();
    expect(store.getState().view).toEqual({ kind: "orchestration", id: "o9" });
    expect(transport.callsTo("create_leader_orchestration")[0]).toEqual({
      method: "create_leader_orchestration",
      params: {
        goal: "Paginate the API",
        repo_path: "/work/app",
        leader: { provider: "claude_code", model: "claude-opus-5-5" },
        concurrency: 4,
        allowed_commands: ["npm test"],
        bypass_permissions: true,
        confirm_dirty: false,
      },
    });
    expect(transport.callsTo("create_orchestration")).toHaveLength(0);
  });

  it("sends an empty leader model as the CLI's default", async () => {
    const transport = readyTransport().on("create_leader_orchestration", detail("o9"));
    const { user } = await setup({ transport });
    await fillLeader(user);
    await user.click(start());
    await waitFor(() => {
      expect(transport.callsTo("create_leader_orchestration")).toHaveLength(1);
    });
    expect(transport.callsTo("create_leader_orchestration")[0]).toMatchObject({
      params: { leader: { provider: "claude_code", model: null } },
    });
  });

  it("shows the core's field errors next to their inputs, and clears one when its field changes", async () => {
    const transport = readyTransport().on("create_leader_orchestration", () => {
      throw new ApiCallError({
        code: "invalid_input",
        message: "invalid input",
        fields: [
          { field: "goal", message: "must be at most 4000 characters" },
          { field: "leader.model", message: "contains a control character" },
        ],
        details: null,
      });
    });
    const { user } = await setup({ transport });
    await fillLeader(user);

    await user.click(start());

    expect(await screen.findByLabelText(GOAL)).toHaveAccessibleDescription("Goal must be at most 4000 characters");
    expect(screen.getByLabelText("Model")).toHaveAccessibleDescription("Model contains a control character");
    await user.type(screen.getByLabelText(GOAL), "!");
    expect(screen.getByLabelText(GOAL)).not.toHaveAttribute("aria-invalid");
    expect(screen.getByLabelText("Model")).toHaveAttribute("aria-invalid", "true");
  });

  it("shows a repository refusal from the core next to the repository", async () => {
    const transport = readyTransport().on("create_leader_orchestration", () => {
      throw new ApiCallError({ code: "repo_not_found", message: "no such directory: /work/app", fields: [], details: null });
    });
    const { user } = await setup({ transport });
    await fillLeader(user);
    await user.click(start());
    expect(await screen.findByText("no such directory: /work/app")).toBeInTheDocument();
    expect(screen.getByLabelText("Repository")).toHaveAttribute("aria-invalid", "true");
  });

  it("tells the user when the core cannot start the leader, and keeps the form", async () => {
    const transport = readyTransport().on("create_leader_orchestration", () => {
      throw new ApiCallError({ code: "leader_unavailable", message: "claude was not found", fields: [], details: null });
    });
    const { user, store } = await setup({ transport });
    await fillLeader(user);
    await user.click(start());
    const toast = await screen.findByRole("alert");
    expect(toast).toHaveTextContent("The leader could not be started.");
    expect(toast).toHaveTextContent("claude was not found");
    expect(screen.getByLabelText(GOAL)).toHaveValue("Paginate the API");
    expect(store.getState().view.kind).not.toBe("orchestration");
  });

  it("asks before starting on a dirty tree, then creates with confirm_dirty", async () => {
    const dirty = { ...cleanRepository, dirty_count: 52, dirty_paths: ["src/a.ts", "README.md"] };
    const transport = readyTransport().on("create_leader_orchestration", detail("o9"));
    const { user, store } = await setup({ transport, repository: dirty });
    await fillLeader(user);

    await user.click(start());
    const dialog = await screen.findByRole("dialog", { name: "Uncommitted changes in the repository" });
    expect(transport.callsTo("create_leader_orchestration")).toHaveLength(0);
    await user.click(within(dialog).getByRole("button", { name: "Start anyway" }));

    await waitFor(() => {
      expect(store.getState().view.kind).toBe("orchestration");
    });
    expect(transport.callsTo("create_leader_orchestration")[0]).toMatchObject({ params: { confirm_dirty: true } });
  });

  it("shows a submitting state and ignores a second click", async () => {
    let finish: () => void = () => undefined;
    const transport = readyTransport().on(
      "create_leader_orchestration",
      () =>
        new Promise((resolve) => {
          finish = () => {
            resolve(detail("o9"));
          };
        }),
    );
    const { user, store } = await setup({ transport });
    await fillLeader(user);

    await user.click(start());
    const busy = await screen.findByRole("button", { name: "Starting..." });
    expect(busy).toHaveAttribute("aria-busy", "true");
    expect(screen.getByRole("form")).toHaveAttribute("aria-busy", "true");
    expect(screen.getByLabelText(GOAL)).toBeDisabled();
    await user.click(busy);
    expect(transport.callsTo("create_leader_orchestration")).toHaveLength(1);

    finish();
    await waitFor(() => {
      expect(store.getState().view.kind).toBe("orchestration");
    });
  });

  it("does not start when Enter is pressed in a field", async () => {
    const { user, transport } = await setup();
    await fillLeader(user);
    await user.type(screen.getByLabelText("Model"), "{Enter}");
    expect(transport.callsTo("create_leader_orchestration")).toHaveLength(0);
  });
});

describe("NewOrchestrationPage: commands workers may run", () => {
  it("adds and removes entries, refusing duplicates and bad entries", async () => {
    const { user } = await setup();

    await addCommand(user, "npm test");
    await addCommand(user, "cargo test");
    expect(screen.getByText("npm test")).toBeInTheDocument();
    expect(screen.getByText("cargo test")).toBeInTheDocument();
    expect(screen.getByLabelText("New command")).toHaveValue("");

    await addCommand(user, "npm test");
    expect(screen.getByText("Command is listed more than once")).toBeInTheDocument();
    expect(screen.getAllByText("npm test")).toHaveLength(1);

    await user.clear(screen.getByLabelText("New command"));
    await user.type(screen.getByLabelText("New command"), "rm (x){Enter}");
    expect(screen.getByText("Command contains a parenthesis")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Remove npm test" }));
    expect(screen.queryByText("npm test")).not.toBeInTheDocument();
    expect(screen.getByText("cargo test")).toBeInTheDocument();
  });

  it("closes the entry field with Escape and brings back + Add", async () => {
    const { user } = await setup();
    await user.click(screen.getByRole("button", { name: "+ Add" }));
    await user.keyboard("{Escape}");
    expect(screen.queryByLabelText("New command")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "+ Add" })).toBeInTheDocument();
  });

  it("shows the core's error for an entry", async () => {
    const transport = readyTransport().on("create_leader_orchestration", () => {
      throw new ApiCallError({
        code: "invalid_input",
        message: "invalid input",
        fields: [{ field: "allowed_commands[0]", message: "contains a control character" }],
        details: null,
      });
    });
    const { user } = await setup({ transport });
    await addCommand(user, "ls");
    await fillLeader(user);
    await user.click(start());
    expect(await screen.findByText("Command contains a control character")).toBeInTheDocument();
  });
});

describe("NewOrchestrationPage: manual", () => {
  it("has the fields of the manual form and no leader", async () => {
    await setupManual();
    expect(screen.getByLabelText(NAME)).toBeInTheDocument();
    expect(screen.getByLabelText("Repository")).toBeInTheDocument();
    expect(screen.queryByLabelText("Leader")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Browse" })).not.toBeInTheDocument();
    expect(screen.getByRole("switch", { name: "Let workers skip permission prompts" })).not.toBeChecked();
  });

  it("is disabled until there is a name, a repository that git accepts, and complete subtasks", async () => {
    const { user } = await setupManual();
    expect(start()).toBeDisabled();
    expect(start()).toHaveAccessibleDescription(
      "Add a name. Choose a repository that git accepts. Give every subtask a unique title and a brief.",
    );

    await user.type(screen.getByLabelText(NAME), "Rename the keys");
    await user.type(screen.getByLabelText("Repository"), "/work/app");
    await user.type(screen.getByLabelText("Title of subtask 1"), "Add paging");
    expect(start()).toBeDisabled();

    await user.type(screen.getByLabelText("Brief of subtask 1"), "Do it");
    await waitFor(() => {
      expect(start()).toBeEnabled();
    });
    expect(start()).toHaveAccessibleDescription("Ready to start.");
  });

  it("says how many workers it starts", async () => {
    const { user } = await setupManual();
    await addSubtasks(user, ["one", "two", "three"]);
    expect(start()).toHaveTextContent("Start 3 workers");
  });

  it("goes back to disabled when the repository path changes to one that is refused", async () => {
    const { user } = await setupManual();
    await fillValid(user);
    await user.type(screen.getByLabelText("Repository"), "2");
    await waitFor(() => {
      expect(start()).toBeDisabled();
    });
    expect(await screen.findByText(/This repository has no commits yet/)).toBeInTheDocument();
  });

  it("asks for a name once the field was left empty", async () => {
    const { user } = await setupManual();
    await user.click(screen.getByLabelText(NAME));
    await user.tab();
    expect(await screen.findByText("Name must not be empty")).toBeInTheDocument();
  });

  it("shows a duplicate title next to the second title", async () => {
    const { user } = await setupManual();
    await addSubtasks(user, ["Same", "Same"]);

    const second = screen.getByLabelText("Title of subtask 2");
    expect(second).toHaveAttribute("aria-invalid", "true");
    expect(second).toHaveAccessibleDescription("Title is the same as the title of subtask 1; titles must be unique");
    expect(screen.getByLabelText("Title of subtask 1")).not.toHaveAttribute("aria-invalid");
  });

  it("asks for a title and a brief only after the field was left", async () => {
    const { user } = await setupManual();
    expect(screen.queryByText("Title must not be empty")).not.toBeInTheDocument();

    await user.click(screen.getByLabelText("Title of subtask 1"));
    await user.tab();

    expect(screen.getByText("Title must not be empty")).toBeInTheDocument();
    expect(screen.queryByText("Brief must not be empty")).not.toBeInTheDocument();
  });

  it("reorders with the move buttons, keeping focus on the moved button and announcing the move", async () => {
    const { user } = await setupManual();
    await addSubtasks(user, ["one", "two", "three"]);

    await user.click(screen.getByRole("button", { name: "Move subtask 3 up" }));
    expect(titles()).toEqual(["one", "three", "two"]);

    await user.click(screen.getByRole("button", { name: "Move subtask 1 down" }));
    expect(titles()).toEqual(["three", "one", "two"]);
    expect(screen.getByRole("button", { name: "Move subtask 2 down" })).toHaveFocus();
    expect(screen.getByText("one moved to position 2 of 3")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Move subtask 1 up" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Move subtask 3 down" })).toBeDisabled();
  });

  it("reorders from the keyboard with Alt+Arrow, keeping focus in the field", async () => {
    const { user } = await setupManual();
    await addSubtasks(user, ["one", "two", "three"]);

    screen.getByLabelText("Title of subtask 3").focus();
    await user.keyboard("{Alt>}{ArrowUp}{ArrowUp}{/Alt}");

    expect(titles()).toEqual(["three", "one", "two"]);
    expect(screen.getByLabelText("Title of subtask 1")).toHaveFocus();
  });

  it("removes a subtask, and asks for one when none is left", async () => {
    const { user } = await setupManual();
    await addSubtasks(user, ["one", "two"]);

    await user.click(screen.getByRole("button", { name: "Remove subtask 1" }));
    expect(titles()).toEqual(["two"]);

    await user.click(screen.getByRole("button", { name: "Remove subtask 1" }));
    expect(screen.queryByLabelText(/^Title of subtask/)).not.toBeInTheDocument();
    expect(screen.getByText("Add at least one subtask.")).toBeInTheDocument();
    expect(start()).toBeDisabled();
    expect(start()).toHaveTextContent("Start");
  });

  it("refuses a parallel limit outside the limits", async () => {
    const { user } = await setupManual();
    const field = screen.getByLabelText("Parallel");
    await user.clear(field);
    await user.type(field, "9");
    expect(screen.getByText("Parallel must be between 1 and 8")).toBeInTheDocument();
  });

  it("sends the request, with the opt-in, and opens the new orchestration", async () => {
    const transport = prepare({})
      .on("create_orchestration", detail("o9", "Paginate the API"))
      .on("get_orchestration", detail("o9", "Paginate the API"));
    const store = createAppStore(transport);
    store.selectView({ kind: "new" });
    const user = userEvent.setup();
    render(<App store={store} />);
    await screen.findByRole("option", { name: "Claude Code" });
    await user.click(screen.getByRole("button", { name: /^Me/ }));

    await user.type(screen.getByLabelText(NAME), "Paginate the API");
    await user.type(screen.getByLabelText("Repository"), "/work/app");
    await user.type(screen.getByLabelText("Title of subtask 1"), "Add paging");
    await user.type(screen.getByLabelText("Brief of subtask 1"), "Do it");
    await addCommand(user, "npm test");
    await user.type(screen.getByLabelText("Model"), "sonnet");
    await user.click(screen.getByRole("switch", { name: "Let workers skip permission prompts" }));
    await waitFor(() => {
      expect(start()).toBeEnabled();
    });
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
        bypass_permissions: true,
        confirm_dirty: false,
      },
    });
    expect(transport.callsTo("create_leader_orchestration")).toHaveLength(0);
  });

  it("shows the core's field errors next to their inputs, and clears one when its field changes", async () => {
    const transport = readyTransport().on("create_orchestration", () => {
      throw new ApiCallError({
        code: "invalid_input",
        message: "invalid input",
        fields: [
          { field: "goal", message: "must be at most 4000 characters" },
          { field: "tasks[0].title", message: "is the same as the title of tasks[1]; titles must be unique" },
        ],
        details: null,
      });
    });
    const { user } = await setupManual({ transport });
    await fillValid(user);

    await user.click(start());

    expect(await screen.findByLabelText(NAME)).toHaveAccessibleDescription("Name must be at most 4000 characters");
    expect(screen.getByLabelText("Title of subtask 1")).toHaveAccessibleDescription(
      "Title is the same as the title of subtask 2; titles must be unique",
    );
    await user.type(screen.getByLabelText(NAME), "!");
    expect(screen.getByLabelText(NAME)).not.toHaveAttribute("aria-invalid");
    expect(screen.getByLabelText("Title of subtask 1")).toHaveAttribute("aria-invalid", "true");
  });

  it("shows other failures as an error toast and keeps the form", async () => {
    const transport = readyTransport().on("create_orchestration", () => {
      throw new ApiCallError({ code: "internal", message: "disk is full", fields: [], details: null });
    });
    const { user, store } = await setupManual({ transport });
    await fillValid(user);
    await user.click(start());
    const toast = await screen.findByRole("alert");
    expect(toast).toHaveTextContent("The orchestration could not be created.");
    expect(toast).toHaveTextContent("internal: disk is full");
    expect(screen.getByLabelText(NAME)).toHaveValue("Paginate the API");
    expect(start()).toBeEnabled();
    expect(store.getState().view.kind).not.toBe("orchestration");
  });

  it("shows a repository refusal from the core next to the repository", async () => {
    const transport = readyTransport().on("create_orchestration", () => {
      throw new ApiCallError({ code: "repo_not_found", message: "no such directory: /work/app", fields: [], details: null });
    });
    const { user } = await setupManual({ transport });
    await fillValid(user);
    await user.click(start());
    expect(await screen.findByText("no such directory: /work/app")).toBeInTheDocument();
    expect(screen.getByLabelText("Repository")).toHaveAttribute("aria-invalid", "true");
  });

  it("asks before starting on a dirty tree, then creates with confirm_dirty; Cancel gives focus back to Start", async () => {
    const dirty = { ...cleanRepository, dirty_count: 52, dirty_paths: ["src/a.ts", "README.md"] };
    const transport = readyTransport().on("create_orchestration", detail("o9"));
    const { user, store } = await setupManual({ transport, repository: dirty });
    await fillValid(user);

    await user.click(start());
    const dialog = await screen.findByRole("dialog", { name: "Uncommitted changes in the repository" });
    expect(within(dialog).getByText("src/a.ts")).toBeInTheDocument();
    expect(within(dialog).getByText("and 50 more")).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(start()).toHaveFocus();
    expect(transport.callsTo("create_orchestration")).toHaveLength(0);

    await user.click(start());
    await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Start anyway" }));
    await waitFor(() => {
      expect(store.getState().view.kind).toBe("orchestration");
    });
    expect(transport.callsTo("create_orchestration")[0]).toMatchObject({ params: { confirm_dirty: true } });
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
    const { user, store } = await setupManual({ transport });
    await fillValid(user);

    await user.click(start());
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText("changed-meanwhile.txt")).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Start anyway" }));

    await waitFor(() => {
      expect(store.getState().view.kind).toBe("orchestration");
    });
  });
});
