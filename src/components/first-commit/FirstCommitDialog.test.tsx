import { act, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { FirstCommitOutcome } from "../../bindings/FirstCommitOutcome";
import type { FirstCommitPreview } from "../../bindings/FirstCommitPreview";
import type { FakeTransport } from "../../test/fakeTransport";
import { apiError, emptyPreview, failure, firstCommitPreview, flaggedPreview, FLAGGED, FOLDER, SRC_ENTRIES } from "../../test/firstCommitFixtures";
import { firstCommitBrief } from "../../test/fixtures";
import { readyTransport, renderWithStore } from "../../test/render";
import { FirstCommitDialog } from "./FirstCommitDialog";

const scripted = new WeakSet<FakeTransport>();

/** The dialog on a transport that answers the preview with `preview` (or the function's result). */
function setup(preview?: FirstCommitPreview | (() => FirstCommitPreview), transport: FakeTransport = readyTransport()) {
  // A transport the test scripted for the preview itself (reading, failing, refreshing) keeps its handler.
  if (!scripted.has(transport)) {
    const answer = preview ?? firstCommitPreview();
    transport.on("preview_first_commit", typeof answer === "function" ? answer : () => answer);
  }
  transport.on("get_first_commit_entries", SRC_ENTRIES);
  transport.on("cancel_first_commit_preview", { cancelled: true });
  const handlers = { onClose: vi.fn(), onCommitted: vi.fn(), onAlreadyHasCommit: vi.fn() };
  const view = renderWithStore(<FirstCommitDialog open folder={FOLDER} {...handlers} />, transport);
  return { ...view, ...handlers };
}

/** A transport whose preview never answers: the dialog stays on "Reading the folder". */
function reading() {
  const transport = readyTransport();
  scripted.add(transport);
  transport.on("preview_first_commit", () => new Promise<FirstCommitPreview>(() => undefined));
  return transport;
}

const dialog = () => screen.getByRole("dialog", { name: "Make the first commit" });
const confirmButton = (name: RegExp | string = /^Commit \d/) => screen.getByRole("button", { name });
const nameField = () => screen.getByRole<HTMLInputElement>("textbox", { name: "Name" });
const emailField = () => screen.getByRole<HTMLInputElement>("textbox", { name: "Email" });

async function previewed(preview?: FirstCommitPreview, transport?: FakeTransport) {
  const view = setup(preview, transport);
  await screen.findByText("Initial commit");
  return view;
}

describe("reading the folder", () => {
  it("says so, with Cancel focused and nothing to confirm", async () => {
    setup(undefined, reading());
    expect(await screen.findByText("Reading the folder")).toBeInTheDocument();
    expect(screen.getByText("Briareu asks git what it would add. Nothing is written yet.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
    expect(screen.queryByRole("button", { name: /Commit/ })).not.toBeInTheDocument();
  });

  it("Cancel stops the read for the folder and closes", async () => {
    const transport = reading();
    const { user, onClose } = setup(undefined, transport);
    await user.click(await screen.findByRole("button", { name: "Cancel" }));
    expect(transport.callsTo("cancel_first_commit_preview")).toEqual([{ method: "cancel_first_commit_preview", params: { folder: FOLDER } }]);
    expect(onClose).toHaveBeenCalledOnce();
  });

  it("Escape does the same", async () => {
    const transport = reading();
    const { user, onClose } = setup(undefined, transport);
    await screen.findByText("Reading the folder");
    await user.keyboard("{Escape}");
    expect(transport.callsTo("cancel_first_commit_preview")).toHaveLength(1);
    expect(onClose).toHaveBeenCalledOnce();
  });
});

describe("preview of a plain folder", () => {
  it("states what will happen, where, on which branch and with which message", async () => {
    await previewed();
    expect(within(dialog()).getByText("git init")).toHaveClass("mono");
    expect(dialog()).toHaveTextContent("Briareu will run git init here and make the first commit.");
    expect(screen.getByText(FOLDER)).toBeInTheDocument();
    expect(screen.getByText("main")).toBeInTheDocument();
    expect(screen.getByText("Initial commit")).toBeInTheDocument();
  });

  it("fills the identity from git, with the note that it is used for this commit only", async () => {
    await previewed();
    expect(nameField()).toHaveValue("Sam Rivera");
    expect(emailField()).toHaveValue("sam@example.com");
    expect(screen.getByText("Used for this commit only. To set them for every commit, use git config.")).toBeInTheDocument();
  });

  it("writes the summary lines", async () => {
    await previewed();
    expect(screen.getByText("128 files, 4.2 MB")).toBeInTheDocument();
    expect(screen.getByText("No .gitignore in this folder: every file goes into the commit")).toBeInTheDocument();
    expect(screen.getByText("vendor/pdf-kit/")).toHaveClass("mono");
    expect(dialog()).toHaveTextContent("vendor/pdf-kit/ Has its own git repository: left out");
  });

  it("lists the top level in a tree with its As of line and Refresh", async () => {
    await previewed();
    expect(screen.getByRole("tree", { name: "Files that go into the first commit" })).toBeInTheDocument();
    expect(screen.getByRole("treeitem", { name: /^src,/ })).toBeInTheDocument();
    expect(screen.getByText(/^As of \d\d:\d\d$/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Refresh" })).toBeInTheDocument();
  });

  it("asks for the children of a folder with the preview's token", async () => {
    const { user, transport } = await previewed();
    await user.click(screen.getByRole("treeitem", { name: /^src,/ }));
    expect(await screen.findByRole("treeitem", { name: /^index.ts,/ })).toBeInTheDocument();
    expect(transport.callsTo("get_first_commit_entries")).toEqual([
      { method: "get_first_commit_entries", params: { folder: FOLDER, token: "preview-1", dir: "src", recursive: false } },
    ]);
  });

  it("puts initial focus on Cancel when the identity is filled", async () => {
    await previewed();
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
    });
  });

  it("shows no warning group and no tick when nothing is flagged", async () => {
    await previewed();
    expect(screen.queryByText("Check these first")).not.toBeInTheDocument();
    expect(screen.queryByRole("checkbox")).not.toBeInTheDocument();
    expect(confirmButton("Commit 128 files")).toBeEnabled();
  });

  it("escapes control characters and bidirectional overrides of the folder and the branch", async () => {
    await previewed(firstCommitPreview({ folder: "/work/ev\u202Eil", branch: "ma\u0007in" }));
    expect(screen.getByText("/work/ev<U+202E>il")).toBeInTheDocument();
    expect(screen.getByText("ma\u2407in")).toBeInTheDocument();
  });
});

describe("preview of a repository with no commits", () => {
  it("makes the first commit of the repository, names the staged files and the branch", async () => {
    await previewed(firstCommitPreview({ action: "commit", branch: "trunk", staged: 17, top_gitignore: true, nested_repositories: [], files: 44, bytes: 665_600 }));
    expect(dialog()).toHaveTextContent("Briareu will make the first commit of this repository.");
    expect(screen.getByText("trunk")).toBeInTheDocument();
    expect(screen.getByText("17 files you already staged are included")).toBeInTheDocument();
    expect(screen.queryByText(/No .gitignore/)).not.toBeInTheDocument();
    expect(confirmButton("Commit 44 files")).toBeInTheDocument();
  });

  it("says 1 file for one", async () => {
    await previewed(firstCommitPreview({ files: 1, staged: 1 }));
    expect(screen.getByText("1 file you already staged is included")).toBeInTheDocument();
    expect(confirmButton("Commit 1 file")).toBeInTheDocument();
  });
});

describe("nothing to commit", () => {
  it("says the folder is empty and offers the empty first commit, with no list", async () => {
    await previewed(emptyPreview(true));
    expect(screen.getByText("This folder is empty: the first commit will hold no files. Agents start from nothing.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Make an empty first commit" })).toBeEnabled();
    expect(screen.queryByRole("tree")).not.toBeInTheDocument();
    expect(screen.queryByText(/No .gitignore/)).not.toBeInTheDocument();
  });

  it("says every file is ignored when the folder is not empty, with the same label and no list", async () => {
    await previewed(emptyPreview(false));
    expect(
      screen.getByText("Every file in this folder is ignored: the first commit will hold no files. Agents start from nothing."),
    ).toBeInTheDocument();
    expect(screen.queryByText(/This folder is empty/)).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Make an empty first commit" })).toBeEnabled();
    expect(screen.queryByRole("tree")).not.toBeInTheDocument();
  });

  it("shows no .gitignore line when every file is ignored, whatever the top .gitignore field says", async () => {
    await previewed(emptyPreview(false, { top_gitignore: false }));
    expect(screen.getByText(/Every file in this folder is ignored/)).toBeInTheDocument();
    expect(screen.queryByText(/No .gitignore/)).not.toBeInTheDocument();
  });

  it("shows the no .gitignore line for a normal preview without one", async () => {
    await previewed(firstCommitPreview({ top_gitignore: false }));
    expect(screen.getByText("No .gitignore in this folder: every file goes into the commit")).toBeInTheDocument();
  });

  it("keeps the file list and the count label for a folder that has files", async () => {
    await previewed(firstCommitPreview({ folder_empty: false }));
    expect(screen.getByRole("tree")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Make an empty first commit" })).not.toBeInTheDocument();
  });
});

describe("the identity", () => {
  it("starts on Name when git has nothing, and the button is off", async () => {
    await previewed(firstCommitPreview({ identity: { name: null, email: null } }));
    await waitFor(() => {
      expect(nameField()).toHaveFocus();
    });
    expect(confirmButton()).toBeDisabled();
  });

  it("starts on Email when only the email is missing", async () => {
    await previewed(firstCommitPreview({ identity: { name: "Sam", email: null } }));
    await waitFor(() => {
      expect(emailField()).toHaveFocus();
    });
  });

  it("shows no error until the field loses focus, then says what is wrong", async () => {
    const { user } = await previewed(firstCommitPreview({ identity: { name: "Sam", email: null } }));
    await waitFor(() => {
      expect(emailField()).toHaveFocus();
    });
    expect(screen.queryByText("Enter an email address.")).not.toBeInTheDocument();
    await user.tab();
    expect(await screen.findByText("Enter an email address.")).toBeInTheDocument();
    expect(emailField()).toBeInvalid();
    expect(confirmButton()).toBeDisabled();
  });

  it.each([
    ["name", "Ada <ada>", "The name cannot contain < or >."],
    ["email", "ada @example.com", "The email cannot contain spaces."],
    ["email", "a<b@example.com", "The email cannot contain < or >."],
  ] as const)("says what is wrong with the %s %j", async (field, value, message) => {
    const { user } = await previewed();
    const input = field === "name" ? nameField() : emailField();
    await user.clear(input);
    await user.type(input, value);
    await user.tab();
    expect(await screen.findByText(message)).toBeInTheDocument();
    expect(confirmButton()).toBeDisabled();
  });

  it("turns the button on when both fields are valid", async () => {
    const { user } = await previewed(firstCommitPreview({ identity: { name: null, email: null } }));
    await user.type(nameField(), "Ada Lovelace");
    expect(confirmButton()).toBeDisabled();
    await user.type(emailField(), "ada@example.com");
    expect(confirmButton()).toBeEnabled();
  });

  it("never confirms on Enter in a field: it shows the errors instead", async () => {
    const { user, transport } = await previewed(firstCommitPreview({ identity: { name: "Sam", email: null } }));
    await user.click(emailField());
    await user.keyboard("{Enter}");
    expect(await screen.findByText("Enter an email address.")).toBeInTheDocument();
    await user.type(emailField(), "sam@example.com{Enter}");
    expect(transport.callsTo("make_first_commit")).toHaveLength(0);
  });

  it("never confirms on Enter with a valid identity either", async () => {
    const { user, transport } = await previewed();
    await user.click(nameField());
    await user.keyboard("{Enter}");
    expect(transport.callsTo("make_first_commit")).toHaveLength(0);
    expect(confirmButton()).toBeEnabled();
  });
});

describe("Check these first", () => {
  it("lists what is flagged with its reason, above the tree", async () => {
    await previewed(flaggedPreview());
    const group = screen.getByRole("region", { name: "Check these first" });
    expect(within(group).getByText(".env")).toBeInTheDocument();
    expect(within(group).getByText("May hold a secret")).toBeInTheDocument();
    expect(within(group).getByText("node_modules/")).toBeInTheDocument();
    expect(within(group).getByText("2,411 files, 1.2 GB")).toBeInTheDocument();
    expect(within(group).getByText("Usually build or dependency output")).toBeInTheDocument();
    expect(within(group).getByText("backup/invoices-2023.dump")).toBeInTheDocument();
    expect(within(group).getByText("72 MiB")).toBeInTheDocument();
    expect(within(group).getByText("Over 50 MiB: git hosts warn above 50 MiB, and GitHub refuses files over 100 MiB")).toBeInTheDocument();
    expect(within(group).getByText("The commit would hold 1.3 GB")).toBeInTheDocument();
  });

  it("says how many warnings are not shown", async () => {
    await previewed(flaggedPreview({ flagged_omitted: 12 }));
    expect(screen.getByText("and 12 more in the list")).toBeInTheDocument();
  });

  it("keeps the button off until the tick is on, and the tick starts unticked", async () => {
    const { user } = await previewed(flaggedPreview());
    const tick = screen.getByRole("checkbox", { name: "I checked these files" });
    expect(tick).not.toBeChecked();
    expect(confirmButton("Commit 2,541 files")).toBeDisabled();
    await user.click(tick);
    expect(confirmButton("Commit 2,541 files")).toBeEnabled();
    await user.click(tick);
    expect(confirmButton("Commit 2,541 files")).toBeDisabled();
  });

  it("needs the identity as well as the tick", async () => {
    const { user } = await previewed(flaggedPreview({ identity: { name: "Sam", email: null } }));
    await user.click(screen.getByRole("checkbox"));
    expect(confirmButton("Commit 2,541 files")).toBeDisabled();
  });
});

describe("Refresh", () => {
  it("reads the folder again, clears the tick and keeps what was typed", async () => {
    let call = 0;
    const transport = readyTransport();
    scripted.add(transport);
    transport.on("preview_first_commit", () => (++call === 1 ? flaggedPreview() : flaggedPreview({ token: "preview-2", flagged: FLAGGED.slice(0, 1), files: 2540 })));
    const { user } = setup(undefined, transport);
    await screen.findByText("Check these first");
    await user.clear(nameField());
    await user.type(nameField(), "Ada Lovelace");
    await user.click(screen.getByRole("checkbox"));
    await user.click(screen.getByRole("button", { name: "Refresh" }));
    expect(await screen.findByRole("button", { name: "Commit 2,540 files" })).toBeDisabled();
    expect(screen.getByRole("checkbox")).not.toBeChecked();
    expect(nameField()).toHaveValue("Ada Lovelace");
    expect(transport.callsTo("preview_first_commit")).toHaveLength(2);
    expect(screen.queryByText("The commit would hold 1.3 GB")).not.toBeInTheDocument();
  });
});

describe("confirming", () => {
  const committed: FirstCommitOutcome = { outcome: "committed", first_commit: firstCommitBrief() };

  it("sends the trimmed identity, the preview's token and the tick", async () => {
    const transport = readyTransport().on("make_first_commit", committed);
    const { user, onCommitted } = await previewed(flaggedPreview(), transport);
    await user.clear(nameField());
    await user.type(nameField(), "  Ada Lovelace ");
    await user.click(screen.getByRole("checkbox"));
    await user.click(confirmButton("Commit 2,541 files"));
    expect(transport.callsTo("make_first_commit")).toEqual([
      {
        method: "make_first_commit",
        params: { folder: FOLDER, token: "preview-1", name: "Ada Lovelace", email: "sam@example.com", files_checked: true },
      },
    ]);
    await waitFor(() => {
      expect(onCommitted).toHaveBeenCalledWith(firstCommitBrief());
    });
  });

  it("shows the committing state with nothing to press, and Escape does nothing", async () => {
    let release: (outcome: FirstCommitOutcome) => void = () => undefined;
    const transport = readyTransport().on("make_first_commit", () => new Promise<FirstCommitOutcome>((resolve) => (release = resolve)));
    const { user, onClose } = await previewed(undefined, transport);
    await user.click(confirmButton());
    expect(await screen.findByRole("progressbar", { name: "Making the first commit" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Cancel" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Making the first commit" })).toBeDisabled();
    await user.keyboard("{Escape}");
    expect(onClose).not.toHaveBeenCalled();
    act(() => {
      release(committed);
    });
  });

  it("does not run twice on a double click", async () => {
    const transport = readyTransport().on("make_first_commit", committed);
    const { user } = await previewed(undefined, transport);
    await user.dblClick(confirmButton());
    expect(transport.callsTo("make_first_commit")).toHaveLength(1);
  });

  it("shows the new preview with the banner when the folder changed, clears the tick and keeps the identity", async () => {
    const next = flaggedPreview({ token: "preview-2", files: 2544 });
    const transport = readyTransport().on("make_first_commit", { outcome: "changed", preview: next });
    const { user, onCommitted } = await previewed(flaggedPreview(), transport);
    await user.clear(emailField());
    await user.type(emailField(), "ada@example.com");
    await user.click(screen.getByRole("checkbox"));
    await user.click(confirmButton("Commit 2,541 files"));
    const banner = await screen.findByRole("status");
    expect(banner).toHaveTextContent("The folder changed since the preview. Nothing was done, not even git init. This is the folder now: check it again.");
    expect(await screen.findByRole("button", { name: "Commit 2,544 files" })).toBeDisabled();
    expect(screen.getByRole("checkbox")).not.toBeChecked();
    expect(emailField()).toHaveValue("ada@example.com");
    expect(onCommitted).not.toHaveBeenCalled();
  });

  it("leaves git init out of the banner when the repository already exists", async () => {
    const next = firstCommitPreview({ token: "preview-2", action: "commit" });
    const transport = readyTransport().on("make_first_commit", { outcome: "changed", preview: next });
    const { user } = await previewed(undefined, transport);
    await user.click(confirmButton());
    expect(await screen.findByRole("status")).toHaveTextContent("The folder changed since the preview. Nothing was done. This is the folder now: check it again.");
  });

  it("tells the caller when the folder already has a commit", async () => {
    const transport = readyTransport().on("make_first_commit", { outcome: "already_has_commit", head_ref: "refs/heads/main", head_commit: "abc1234" });
    const { user, onAlreadyHasCommit } = await previewed(undefined, transport);
    await user.click(confirmButton());
    await waitFor(() => {
      expect(onAlreadyHasCommit).toHaveBeenCalledOnce();
    });
  });
});

describe("failures", () => {
  const failing = (failureOverrides = {}) =>
    readyTransport().on("make_first_commit", () => {
      throw apiError("first_commit_failed", { kind: "first_commit_failed", failure: failure(failureOverrides) });
    });

  it("shows a hook's refusal in plain words with its output, and Try again reads a new preview", async () => {
    const transport = failing();
    const { user } = await previewed(undefined, transport);
    await user.click(confirmButton());
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("A hook, signing or git stopped the commit. Nothing was committed. Your files were not touched.");
    expect(alert).toHaveTextContent("git init already ran here, so this folder is now a repository with no commits.");
    const output = screen.getByRole("region", { name: "Output of git and the hooks" });
    expect(output).toHaveTextContent("pre-commit husky - pre-commit script failed (code 1)");
    expect(output).toHaveAttribute("tabindex", "0");
    expect(screen.getByRole("button", { name: "Try again" })).toHaveFocus();
    expect(screen.queryByRole("button", { name: /Commit/ })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("Initial commit")).toBeInTheDocument();
    expect(transport.callsTo("preview_first_commit")).toHaveLength(2);
    expect(nameField()).toHaveValue("Sam Rivera");
  });

  it("says a hook that changed the files had its commit removed", async () => {
    const { user } = await previewed(undefined, failing({ stage: "hook_changed_files", output: "prettier --write src/render.ts", initialized: false }));
    await user.click(confirmButton());
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("A hook of yours changed the files. Briareu removed its commit, so nothing is committed. Your files were not touched.");
    expect(alert).not.toHaveTextContent("already ran");
  });

  it("shows the reason when git printed nothing", async () => {
    const { user } = await previewed(undefined, failing({ stage: "read", output: "", message: "Could not read src/secret.txt", initialized: false }));
    await user.click(confirmButton());
    expect(await screen.findByRole("alert")).toHaveTextContent("Briareu could not read the folder.");
    expect(screen.getByRole("region", { name: "Output of git and the hooks" })).toHaveTextContent("Could not read src/secret.txt");
  });

  it("maps control characters of the output to visible symbols", async () => {
    const { user } = await previewed(undefined, failing({ output: "line one\nbad\u202E\u0007line" }));
    await user.click(confirmButton());
    const output = await screen.findByRole("region", { name: "Output of git and the hooks" });
    expect(output.textContent).toBe("line one\nbad<U+202E>\u2407line");
  });

  it("explains a folder that cannot take a first commit", async () => {
    const transport = readyTransport();
    scripted.add(transport);
    transport.fail("preview_first_commit", {
      code: "first_commit_blocked",
      details: { kind: "first_commit_blocked", blocker: { kind: "inside_repository", root: "/home/user" } },
    });
    setup(undefined, transport);
    expect(await screen.findByRole("alert")).toHaveTextContent("This folder is inside another git repository.");
    expect(screen.getByRole("button", { name: "Try again" })).toBeInTheDocument();
  });

  it("closes through the caller when the preview finds a commit", async () => {
    const transport = readyTransport();
    scripted.add(transport);
    transport.fail("preview_first_commit", {
      code: "first_commit_blocked",
      details: { kind: "first_commit_blocked", blocker: { kind: "has_commits" } },
    });
    const { onAlreadyHasCommit } = setup(undefined, transport);
    await waitFor(() => {
      expect(onAlreadyHasCommit).toHaveBeenCalledOnce();
    });
  });

  it("offers Try again for an expired preview", async () => {
    const transport = readyTransport().fail("make_first_commit", { code: "preview_expired" });
    const { user } = await previewed(undefined, transport);
    await user.click(confirmButton());
    expect(await screen.findByRole("alert")).toHaveTextContent("The preview is out of date. Try again to read the folder once more.");
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("Initial commit")).toBeInTheDocument();
  });
});

describe("closing", () => {
  it("Cancel and Escape close a preview without writing anything", async () => {
    const { user, onClose, transport } = await previewed();
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(2);
    expect(transport.callsTo("make_first_commit")).toHaveLength(0);
    expect(transport.callsTo("cancel_first_commit_preview")).toHaveLength(0);
  });

  it("is a modal dialog whose buttons are all plain buttons", async () => {
    await previewed();
    const buttons = within(dialog()).getAllByRole("button");
    expect(buttons.every((button) => button.getAttribute("type") === "button")).toBe(true);
    expect(dialog()).toHaveAttribute("aria-modal", "true");
  });
});
