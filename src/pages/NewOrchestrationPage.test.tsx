import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent, { type UserEvent } from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import type { ApiError } from "../bindings/ApiError";
import type { AppInfo } from "../bindings/AppInfo";
import type { FirstCommitOffer } from "../bindings/FirstCommitOffer";
import type { FirstCommitOutcome } from "../bindings/FirstCommitOutcome";
import type { SandboxSupport } from "../bindings/SandboxSupport";
import type { RepoPreflight } from "../bindings/RepoPreflight";
import { App } from "../App";
import { createAppStore } from "../lib/appStore";
import { ApiCallError } from "../lib/transport";
import type { FakeTransport } from "../test/fakeTransport";
import { apiError, FOLDER, firstCommitPreview } from "../test/firstCommitFixtures";
import { appInfo, firstCommitBrief } from "../test/fixtures";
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

  it("says when a CLI cannot use Briareu's tools", async () => {
    await setup({
      info: appInfo({
        leaders: [{ provider: "claude_code", label: "Claude Code", installed: true, supports_tools: false }],
      }),
    });
    expect(screen.getByRole("option", { name: "Claude Code (cannot use Briareu's tools)" })).toBeDisabled();
    expect(screen.getByText("Claude Code cannot use Briareu's tools, so it cannot lead.")).toBeVisible();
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
    const message = await screen.findByText("This repository has no commits yet.");
    expect(screen.getByLabelText("Repository")).toHaveAttribute("aria-invalid", "true");
    expect(screen.getByLabelText("Repository")).toHaveAccessibleDescription(expect.stringContaining(message.textContent));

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
        allow_git_remotes: false,
        confirm_dirty: false,
        leader_config: "isolated",
        workers_config: "isolated",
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
        allow_git_remotes: false,
        confirm_dirty: false,
        workers_config: "isolated",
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

// --- Permission settings (rules 2c and 2d, decisions 1 and 2) ---

const SKIP = "Let workers skip permission prompts";
const REMOTES = "Let agents use git remotes";

describe("NewOrchestrationPage: the repository note", () => {
  it("says under the field, in both forms, that the work reaches the folder only when applied", async () => {
    const { user } = await setup();
    const note = "Agents work in isolated copies. Their accepted work reaches this folder when you apply it, never as a commit.";
    expect(screen.getByText(note)).toBeInTheDocument();
    expect(screen.getByLabelText("Repository")).toHaveAccessibleDescription(note);
    await user.click(screen.getByRole("button", { name: /^Me/ }));
    // The manual form draws the note once, across both columns of the row, and the input is still described by it.
    expect(screen.getAllByText(note)).toHaveLength(1);
    expect(screen.getByText(note).tagName).toBe("P");
    expect(screen.getByLabelText("Repository")).toHaveAccessibleDescription(note);
  });
});

describe("NewOrchestrationPage: git remotes", () => {
  it("is off by default and says it covers remote commands only", async () => {
    await setup();
    const remotes = screen.getByRole("switch", { name: REMOTES });
    expect(remotes).not.toBeChecked();
    expect(remotes).toHaveAccessibleDescription(
      "Off by default. Lets push, pull, fetch, clone and remote changes follow the permissions above, and shows each one in Needs you. Git commands aimed at other folders or branches stay blocked.",
    );
  });

  it("is sent in the leader request when turned on", async () => {
    const transport = readyTransport().on("create_leader_orchestration", detail("o9"));
    const { user } = await setup({ transport });
    await fillLeader(user);
    await user.click(screen.getByRole("switch", { name: REMOTES }));
    expect(screen.getByRole("switch", { name: REMOTES })).toBeChecked();
    await user.click(start());
    await waitFor(() => {
      expect(transport.callsTo("create_leader_orchestration")).toHaveLength(1);
    });
    expect(transport.callsTo("create_leader_orchestration")[0]).toMatchObject({
      params: { allow_git_remotes: true, bypass_permissions: false },
    });
  });

  it("is sent in the manual request when turned on", async () => {
    const transport = readyTransport().on("create_orchestration", detail("o9"));
    const { user } = await setupManual({ transport });
    await fillValid(user);
    await user.click(screen.getByRole("switch", { name: REMOTES }));
    await user.click(start());
    await waitFor(() => {
      expect(transport.callsTo("create_orchestration")).toHaveLength(1);
    });
    expect(transport.callsTo("create_orchestration")[0]).toMatchObject({ params: { allow_git_remotes: true } });
  });

  it("sends false when the switch was never touched", async () => {
    const transport = readyTransport().on("create_leader_orchestration", detail("o9"));
    const { user } = await setup({ transport });
    await fillLeader(user);
    await user.click(start());
    await waitFor(() => {
      expect(transport.callsTo("create_leader_orchestration")).toHaveLength(1);
    });
    expect(transport.callsTo("create_leader_orchestration")[0]).toMatchObject({ params: { allow_git_remotes: false } });
  });
});

describe("NewOrchestrationPage: skip permission prompts", () => {
  const WHAT = "Everything runs without asking, except the git commands Briareu blocks and writes outside the worktree.";
  const LIMIT =
    "Blocking works on the commands an agent asks to run. A script or another tool that reaches the same effect is not caught.";

  it("says what it allows, what stays blocked, and that blocking has limits (leader form: never the leader)", async () => {
    await setup();
    const skip = screen.getByRole("switch", { name: SKIP });
    expect(skip).toBeEnabled();
    expect(skip).toHaveAccessibleDescription(`${WHAT} Never the leader. ${LIMIT}`);
  });

  it("says the same in the manual form, without the leader", async () => {
    await setupManual();
    expect(screen.getByRole("switch", { name: SKIP })).toHaveAccessibleDescription(`${WHAT} ${LIMIT}`);
  });

  it.each<[string, SandboxSupport, string]>([
    [
      "Linux without both programs",
      { kind: "missing", packages: ["bwrap", "socat"] },
      "Needs bubblewrap and socat Linux only. Install both, then open this form again.",
    ],
    [
      "Linux without socat",
      { kind: "missing", packages: ["socat"] },
      "Needs bubblewrap and socat Linux only. Install socat, then open this form again.",
    ],
    [
      "Linux without bubblewrap",
      { kind: "missing", packages: ["bwrap"] },
      "Needs bubblewrap and socat Linux only. Install bubblewrap, then open this form again.",
    ],
    ["native Windows", { kind: "unsupported_platform" }, "Not available on Windows"],
  ])("is disabled and says why on %s", async (_name, sandbox, description) => {
    const info = appInfo();
    const { user } = await setup({ info: { ...info, tools: { ...info.tools, sandbox } } });
    const skip = screen.getByRole("switch", { name: SKIP });
    expect(skip).toBeDisabled();
    expect(skip).not.toBeChecked();
    expect(skip).toHaveAccessibleDescription(description);
    expect(screen.queryByText(WHAT, { exact: false })).not.toBeInTheDocument();
    await user.click(skip);
    expect(skip).not.toBeChecked();
    // The remotes switch is a separate setting and stays usable.
    expect(screen.getByRole("switch", { name: REMOTES })).toBeEnabled();
  });

  it("is disabled the same way in the manual form, and the request does not ask for it", async () => {
    const info = appInfo();
    const transport = readyTransport().on("create_orchestration", detail("o9"));
    const { user } = await setupManual({
      transport,
      info: { ...info, tools: { ...info.tools, sandbox: { kind: "unsupported_platform" } } },
    });
    expect(screen.getByRole("switch", { name: SKIP })).toBeDisabled();
    await fillValid(user);
    await user.click(start());
    await waitFor(() => {
      expect(transport.callsTo("create_orchestration")).toHaveLength(1);
    });
    expect(transport.callsTo("create_orchestration")[0]).toMatchObject({ params: { bypass_permissions: false } });
  });
});

// --- Start from a plain folder (rules 58, 59 and 75) ---

const offered = (init: boolean): FirstCommitOffer => ({ kind: "offered", folder: FOLDER, init });
const refusal = (code: "repo_not_git" | "repo_no_commits", offer: FirstCommitOffer | null): ApiError => ({
  code,
  message: code,
  fields: [],
  details: offer === null ? null : { kind: "first_commit_offer", offer },
});
const committedOutcome: FirstCommitOutcome = { outcome: "committed", first_commit: firstCommitBrief() };

/**
 * The form on a transport whose check refuses `FOLDER` with `answer()` (it can change after the
 * commit) and finds a clean repository anywhere else; the path is typed.
 */
async function setupFolder(
  answer: () => ApiError | null,
  { manual = false, transport = readyTransport() }: { manual?: boolean; transport?: FakeTransport } = {},
) {
  transport.on("app_info", appInfo()).on("preflight_repository", (request) => {
    const refused = request.params.path === FOLDER ? answer() : null;
    if (refused !== null) {
      throw new ApiCallError(refused);
    }
    return { ...cleanRepository, repo_root: request.params.path };
  });
  const rendered = renderWithStore(<NewOrchestrationPage preflightDelayMs={0} />, transport);
  await screen.findAllByRole("option");
  if (manual) {
    await rendered.user.click(screen.getByRole("button", { name: /^Me/ }));
  }
  await rendered.user.type(screen.getByLabelText("Repository"), FOLDER);
  return { ...rendered, transport };
}

const makeButton = () => screen.queryByRole("button", { name: "Make the first commit..." });

describe.each([
  ["leader", false],
  ["manual", true],
] as const)("NewOrchestrationPage: a folder that is not a repository yet (%s form)", (_name, manual) => {
  it("says so with the action beside it, and Start stays unavailable", async () => {
    await setupFolder(() => refusal("repo_not_git", offered(true)), { manual });
    expect(await screen.findByText("This folder is not a git repository yet.")).toBeInTheDocument();
    expect(await screen.findByRole("button", { name: "Make the first commit..." })).toBeInTheDocument();
    const field = screen.getByLabelText("Repository");
    expect(field).not.toHaveAttribute("aria-invalid");
    expect(field).toHaveAccessibleDescription(expect.stringContaining("This folder is not a git repository yet."));
    expect(screen.getByText("Make the first commit to start")).toBeInTheDocument();
    expect(start()).toBeDisabled();
    expect(start()).toHaveAccessibleDescription(expect.stringContaining("Make the first commit of this folder."));
    expect(screen.queryByText("Make a first commit, then try again.", { exact: false })).not.toBeInTheDocument();
  });

  it("says a repository without commits has none yet, with the same action", async () => {
    await setupFolder(() => refusal("repo_no_commits", offered(false)), { manual });
    expect(await screen.findByText("This repository has no commits yet.")).toBeInTheDocument();
    expect(makeButton()).toBeInTheDocument();
    expect(start()).toBeDisabled();
  });

  it("names the folder to choose inside a repository without commits, with no action", async () => {
    await setupFolder(() => refusal("repo_no_commits", { kind: "inside_repository", root: "/home/user/old-site" }), { manual });
    const sentence = await screen.findByText(/This folder is inside the git repository at/);
    expect(sentence).toHaveTextContent(
      "This folder is inside the git repository at /home/user/old-site, which has no commits yet. Choose that folder to make its first commit.",
    );
    expect(within(sentence).getByText("/home/user/old-site")).toHaveClass("mono");
    expect(makeButton()).not.toBeInTheDocument();
    expect(screen.queryByText("Make the first commit to start")).not.toBeInTheDocument();
    expect(start()).toBeDisabled();
  });

  it.each(["home", "filesystem_root", "drive_root"] as const)("does not offer it for the %s", async (reason) => {
    await setupFolder(() => refusal("repo_not_git", { kind: "protected_folder", reason }), { manual });
    expect(
      await screen.findByText("Briareu does not make a repository of this folder. Choose your project's folder."),
    ).toBeInTheDocument();
    expect(makeButton()).not.toBeInTheDocument();
    expect(start()).toBeDisabled();
  });

  it("keeps today's refusal, as an error, when there is no offer", async () => {
    await setupFolder(() => refusal("repo_not_git", null), { manual });
    expect(await screen.findByText("This folder is not a git repository.")).toBeInTheDocument();
    expect(screen.getByLabelText("Repository")).toHaveAttribute("aria-invalid", "true");
    expect(makeButton()).not.toBeInTheDocument();
  });

  it("opens the dialog on the folder and gives focus back to the action when it is cancelled", async () => {
    const transport = readyTransport()
      .on("preview_first_commit", firstCommitPreview())
      .on("cancel_first_commit_preview", { cancelled: true });
    const { user } = await setupFolder(() => refusal("repo_not_git", offered(true)), { manual, transport });
    await user.click(await screen.findByRole("button", { name: "Make the first commit..." }));
    const dialog = await screen.findByRole("dialog", { name: "Make the first commit" });
    expect(transport.callsTo("preview_first_commit")).toEqual([{ method: "preview_first_commit", params: { folder: FOLDER } }]);

    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    });
    expect(screen.getByRole("button", { name: "Make the first commit..." })).toHaveFocus();
    expect(start()).toBeDisabled();
    expect(screen.queryByText(/First commit made/)).not.toBeInTheDocument();
  });

  it("closes the dialog after the commit, toasts, checks the folder again and gives focus to the field", async () => {
    let committed = false;
    const transport = readyTransport()
      .on("preview_first_commit", firstCommitPreview())
      .on("make_first_commit", () => {
        committed = true;
        return committedOutcome;
      });
    const { user } = await setupFolder(() => (committed ? null : refusal("repo_not_git", offered(true))), { manual, transport });
    await user.click(await screen.findByRole("button", { name: "Make the first commit..." }));
    await user.click(await screen.findByRole("button", { name: "Commit 128 files" }));

    expect(await screen.findByText("First commit made on main: 1a2b3c4, 128 files")).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    });
    await waitFor(() => {
      expect(transport.callsTo("preflight_repository").length).toBeGreaterThanOrEqual(2);
    });
    expect(makeButton()).not.toBeInTheDocument();
    expect(screen.queryByText("This folder is not a git repository yet.")).not.toBeInTheDocument();
    expect(screen.getByLabelText("Repository")).toHaveFocus();
    if (!manual) {
      // The leader form shows the branch and the clean tree, and no dirty-tree warning follows.
      expect(await screen.findByText("main, clean working tree")).toBeInTheDocument();
    }
    expect(screen.queryByText("Make the first commit to start")).not.toBeInTheDocument();
  });

  it("starts once the folder has its commit", async () => {
    let committed = false;
    const transport = readyTransport()
      .on("preview_first_commit", firstCommitPreview())
      .on("make_first_commit", () => {
        committed = true;
        return committedOutcome;
      });
    const { user } = await setupFolder(() => (committed ? null : refusal("repo_not_git", offered(true))), { manual, transport });
    if (manual) {
      await user.type(screen.getByLabelText(NAME), "Paginate the API");
      await user.type(screen.getByLabelText("Title of subtask 1"), "Add paging");
      await user.type(screen.getByLabelText("Brief of subtask 1"), "Do it");
    } else {
      await user.type(screen.getByLabelText(GOAL), "Paginate the API");
    }
    await user.click(await screen.findByRole("button", { name: "Make the first commit..." }));
    expect(start()).toBeDisabled();
    await user.click(await screen.findByRole("button", { name: "Commit 128 files" }));
    await waitFor(() => {
      expect(start()).toBeEnabled();
    });
  });

  it("toasts that the folder already has a commit and checks again", async () => {
    let hasCommit = false;
    const transport = readyTransport().on("preview_first_commit", () => {
      hasCommit = true;
      throw apiError("first_commit_blocked", { kind: "first_commit_blocked", blocker: { kind: "has_commits" } });
    });
    const { user } = await setupFolder(() => (hasCommit ? null : refusal("repo_not_git", offered(true))), { manual, transport });
    await user.click(await screen.findByRole("button", { name: "Make the first commit..." }));

    expect(await screen.findByText("This folder already has a commit")).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    });
    await waitFor(() => {
      expect(makeButton()).not.toBeInTheDocument();
    });
    expect(transport.callsTo("preflight_repository").length).toBeGreaterThanOrEqual(2);
    expect(screen.getByLabelText("Repository")).toHaveFocus();
  });
});

describe("NewOrchestrationPage: a refusal from the core at submit", () => {
  it("keeps showing the core's sentence next to the repository", async () => {
    const transport = readyTransport().on("create_leader_orchestration", () => {
      throw new ApiCallError(refusal("repo_no_commits", null));
    });
    const { user } = await setup({ transport });
    await fillLeader(user);
    await user.click(start());
    expect(await screen.findByText("repo_no_commits")).toBeInTheDocument();
  });
});

describe("NewOrchestrationPage: agent configuration", () => {
  const TITLE = "Your whole configuration loads with the same permissions as your terminal";
  const mineInfo = (overrides: Partial<AppInfo> = {}) =>
    appInfo({ agent_defaults: { leader: "mine", workers: "mine" }, ...overrides });
  const radio = (group: string, name: string) => within(screen.getByRole("radiogroup", { name: group })).getByRole("radio", { name });

  it("shows the Isolated default with no warning once the app info lands", async () => {
    await setup();
    expect(radio("Agent configuration", "Isolated")).toHaveAttribute("aria-checked", "true");
    expect(radio("Agent configuration", "Mine")).toHaveAttribute("aria-checked", "false");
    expect(screen.queryByText(TITLE)).not.toBeInTheDocument();
  });

  it("shows Isolated, disabled, until the app info lands", () => {
    const transport = readyTransport().on("app_info", () => new Promise(() => undefined));
    renderWithStore(<NewOrchestrationPage preflightDelayMs={0} />, transport);
    expect(radio("Agent configuration", "Isolated")).toHaveAttribute("aria-checked", "true");
    expect(radio("Agent configuration", "Isolated")).toBeDisabled();
    expect(radio("Agent configuration", "Mine")).toBeDisabled();
    expect(screen.queryByRole("button", { name: "Choose separately" })).not.toBeInTheDocument();
  });

  it("starts from the Settings default", async () => {
    await setup({ info: mineInfo() });
    expect(radio("Agent configuration", "Mine")).toHaveAttribute("aria-checked", "true");
    expect(screen.getByText(TITLE)).toBeInTheDocument();
  });

  it("shows the warning when Mine is chosen, keeps focus on the control and sends both sources", async () => {
    const transport = prepare({}).on("create_leader_orchestration", detail("o9"));
    const { user } = renderWithStore(<NewOrchestrationPage preflightDelayMs={0} />, transport);
    await screen.findAllByRole("option");
    await fillLeader(user);
    await user.click(radio("Agent configuration", "Mine"));

    expect(screen.getByText(TITLE).closest('[role="status"]')).not.toBeNull();
    expect(radio("Agent configuration", "Mine")).toHaveFocus();
    await user.click(start());
    await waitFor(() => {
      expect(transport.callsTo("create_leader_orchestration")).toHaveLength(1);
    });
    expect(transport.callsTo("create_leader_orchestration")[0]).toMatchObject({
      params: { leader_config: "mine", workers_config: "mine" },
    });
  });

  it("names the files the repository check found and the refused subagents", async () => {
    const repository: RepoPreflight = {
      ...cleanRepository,
      user_config: {
        left_out: ["CLAUDE.local.md", ".claude/skills/deploy/SKILL.md"],
        left_out_more: 3,
        local_settings_load: false,
        isolated_agents: ["db-expert"],
        isolated_agents_more: 0,
      },
    };
    const { user } = await setup({ info: mineInfo(), repository });
    // Before the folder is checked the generic sentences stand.
    expect(screen.getByText(/Files you have not committed/)).toBeInTheDocument();
    await fillLeader(user);
    expect(await screen.findByText("CLAUDE.local.md")).toBeInTheDocument();
    expect(screen.getByText(".claude/skills/deploy/SKILL.md")).toBeInTheDocument();
    expect(screen.getByText("and 3 more")).toBeInTheDocument();
    expect(screen.getByText("db-expert")).toBeInTheDocument();
    expect(screen.getByText(/Here Claude Code keeps local settings/)).toBeInTheDocument();
  });

  it("changes what Briareu still refuses with the git remotes switch", async () => {
    const { user } = await setup({ info: mineInfo() });
    expect(screen.getByText(/reach beyond an agent's folder/)).toBeInTheDocument();
    await user.click(screen.getByRole("switch", { name: "Let agents use git remotes" }));
    expect(screen.getByText(/aimed at another folder or branch/)).toBeInTheDocument();
  });

  it("splits into Leader and Workers rows and joins again by keyboard, taking the leader's value", async () => {
    const { user } = await setup({ info: mineInfo({ agent_defaults: { leader: "mine", workers: "isolated" } }) });
    // The defaults differ, so the form starts split.
    expect(radio("Leader", "Mine")).toHaveAttribute("aria-checked", "true");
    expect(radio("Workers", "Isolated")).toHaveAttribute("aria-checked", "true");
    expect(screen.getByText(TITLE)).toBeInTheDocument();

    await user.click(radio("Workers", "Isolated"));
    await user.keyboard("{ArrowRight}");
    expect(radio("Workers", "Mine")).toHaveAttribute("aria-checked", "true");
    expect(radio("Leader", "Mine")).toHaveAttribute("aria-checked", "true");

    await user.click(radio("Leader", "Mine"));
    await user.keyboard("{ArrowLeft}");
    expect(radio("Leader", "Isolated")).toHaveAttribute("aria-checked", "true");
    expect(radio("Workers", "Mine")).toHaveAttribute("aria-checked", "true");

    screen.getByRole("button", { name: "Use one for both" }).focus();
    await user.keyboard("{Enter}");
    expect(radio("Agent configuration", "Isolated")).toHaveAttribute("aria-checked", "true");
    expect(screen.queryByText(TITLE)).not.toBeInTheDocument();

    screen.getByRole("button", { name: "Choose separately" }).focus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("radiogroup", { name: "Leader" })).toBeInTheDocument();
    expect(screen.getByRole("radiogroup", { name: "Workers" })).toBeInTheDocument();
  });

  it("forces a leader whose CLI cannot load Mine to Isolated, with the reason", async () => {
    const info = mineInfo({
      leaders: [
        { provider: "claude_code", label: "Claude Code", installed: true, supports_tools: true },
        { provider: "codex", label: "Codex", installed: true, supports_tools: true },
      ],
    });
    const transport = prepare({ info }).on("create_leader_orchestration", detail("o9"));
    const { user } = renderWithStore(<NewOrchestrationPage preflightDelayMs={0} />, transport);
    await screen.findAllByRole("option");
    await user.selectOptions(screen.getByLabelText("Leader"), "codex");

    expect(radio("Leader", "Isolated")).toHaveAttribute("aria-checked", "true");
    expect(radio("Leader", "Mine")).toBeDisabled();
    expect(screen.getByText("Codex cannot load your configuration yet, so this role runs isolated.")).toBeInTheDocument();
    await user.click(radio("Leader", "Mine"));
    expect(radio("Leader", "Isolated")).toHaveAttribute("aria-checked", "true");
    // The workers are Mine, so the warning stays.
    expect(radio("Workers", "Mine")).toHaveAttribute("aria-checked", "true");
    expect(screen.getByText(TITLE)).toBeInTheDocument();

    await fillLeader(user);
    await user.click(start());
    await waitFor(() => {
      expect(transport.callsTo("create_leader_orchestration")).toHaveLength(1);
    });
    expect(transport.callsTo("create_leader_orchestration")[0]).toMatchObject({
      params: { leader_config: "isolated", workers_config: "mine" },
    });
  });

  it("shows the core's field error under the control", async () => {
    const transport = readyTransport().on("create_leader_orchestration", () => {
      throw new ApiCallError({
        code: "invalid_input",
        message: "invalid input",
        fields: [{ field: "workers_config", message: "is not supported" }],
        details: null,
      });
    });
    const { user } = await setup({ transport });
    await fillLeader(user);
    await user.click(start());
    const error = await screen.findByText("Agent configuration is not supported");
    expect(error).toBeInTheDocument();
    expect(screen.getByRole("radiogroup", { name: "Agent configuration" })).toHaveAttribute(
      "aria-describedby",
      expect.stringContaining(error.closest("p")?.id ?? "x"),
    );
  });

  describe("manual", () => {
    it("has one control for the workers, with no split", async () => {
      const transport = prepare({ info: mineInfo() }).on("create_orchestration", detail("o9"));
      const { user } = renderWithStore(<NewOrchestrationPage preflightDelayMs={0} />, transport);
      await screen.findAllByRole("option");
      await user.click(screen.getByRole("button", { name: /^Me/ }));
      expect(screen.queryByRole("button", { name: "Choose separately" })).not.toBeInTheDocument();
      expect(radio("Agent configuration", "Mine")).toHaveAttribute("aria-checked", "true");
      expect(screen.getByText(TITLE)).toBeInTheDocument();

      await fillValid(user);
      await user.click(start());
      await waitFor(() => {
        expect(transport.callsTo("create_orchestration")).toHaveLength(1);
      });
      expect(transport.callsTo("create_orchestration")[0]).toMatchObject({ params: { workers_config: "mine" } });
      expect(transport.callsTo("create_orchestration")[0]).not.toMatchObject({ params: { leader_config: expect.anything() as unknown } });
    });

    it("shows no warning when only the leader default is Mine", async () => {
      await setupManual({ info: mineInfo({ agent_defaults: { leader: "mine", workers: "isolated" } }) });
      expect(radio("Agent configuration", "Isolated")).toHaveAttribute("aria-checked", "true");
      expect(screen.queryByText(TITLE)).not.toBeInTheDocument();
    });
  });
});
