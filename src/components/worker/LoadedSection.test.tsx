import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import type { LoadedConfig } from "../../bindings/LoadedConfig";
import type { WorkerView } from "../../bindings/WorkerView";
import { worker } from "../../test/fixtures";
import { LoadedSection } from "./LoadedSection";

const skills = ["deploy", "review-pr", "changelog", "db-migrate", "release-notes", "simplify", "deep-research", "claude-api", "init", "security-review", "update-config"];

const report: LoadedConfig = {
  skills,
  agents: ["reviewer", "db-expert"],
  plugins: [
    { name: "team-tools", builtin: false, path: "/home/me/.claude/plugins/team-tools" },
    { name: "bundled-skills", builtin: true, path: null },
  ],
  mcp_servers: [
    { name: "briareu", origin: "launch", state: "connected", status: "connected" },
    { name: "github", origin: "user", state: "connected", status: "connected" },
    { name: "postgres", origin: "project", state: "pending", status: "pending" },
    { name: "linear", origin: "account", state: "needs_auth", status: "needs-auth" },
    { name: "sentry", origin: "user", state: "failed", status: "failed" },
  ],
};

/** The names paragraph of a group, found from its title. */
function names(title: string): HTMLElement {
  const group = screen.getByText(title).closest("div")?.parentElement;
  const text = group?.querySelector("p");
  if (text === null || text === undefined) {
    throw new Error(`no names under ${title}`);
  }
  return text;
}

function section(overrides: Partial<WorkerView>) {
  return render(<LoadedSection worker={worker("w1", "o1", overrides)} />);
}

describe("LoadedSection", () => {
  it("says nothing from the user's configuration loaded for an Isolated agent, whatever the session listed", () => {
    section({ config_source: "isolated", loaded: report });
    expect(screen.getByRole("heading", { name: "Loaded" })).toBeInTheDocument();
    expect(screen.getByText("Nothing from your configuration")).toBeInTheDocument();
    expect(screen.queryByText("Skills")).toBeNull();
    expect(screen.queryByText("deploy")).toBeNull();
  });

  it("waits for a Mine agent that has not reported yet", () => {
    for (const state of ["queued", "starting", "running"] as const) {
      const { unmount } = section({ config_source: "mine", loaded: null, state });
      expect(screen.getByText("Shown when the agent starts")).toBeInTheDocument();
      unmount();
    }
  });

  it("says a Mine agent that ended without a report did not report", () => {
    for (const state of ["failed", "succeeded", "cancelled", "interrupted"] as const) {
      const { unmount } = section({ config_source: "mine", loaded: null, state });
      expect(screen.getByText("Not reported")).toBeInTheDocument();
      unmount();
    }
  });

  it("lists the four groups with their counts and the built-in mark", () => {
    section({ config_source: "mine", loaded: report });
    const heading = screen.getByRole("heading", { name: "Loaded" });
    expect(heading.closest("section")).toHaveAccessibleName("Loaded");
    expect(screen.getByText("Skills").parentElement).toHaveTextContent("Skills 11");
    expect(screen.getByText("Agents").parentElement).toHaveTextContent("Agents 2");
    expect(screen.getByText("Plugins").parentElement).toHaveTextContent("Plugins 2");
    expect(screen.getByText("MCP servers").parentElement).toHaveTextContent("MCP servers 5");
    expect(names("Agents")).toHaveTextContent(/^reviewer, db-expert$/);
    const plugins = names("Plugins");
    expect(plugins).toHaveTextContent(/^team-tools, bundled-skills built in$/);
    expect(within(plugins).getByText("built in")).toBeInTheDocument();
  });

  it("shows each server with its state in words, and Briareu's own last", () => {
    section({ config_source: "mine", loaded: report });
    const items = screen.getAllByRole("listitem");
    expect(items.map((item) => item.textContent)).toEqual([
      "githubconnected",
      "postgresconnecting when the agent started",
      "linearneeds sign-in",
      "sentryfailed",
      "Briareuconnected",
    ]);
    expect(screen.queryByText("briareu")).toBeNull();
  });

  it("says the servers' tools need the user's permission rules, once, under the servers", () => {
    section({ config_source: "mine", loaded: report });
    expect(screen.getAllByText("Agents can call these servers' tools only where your permission rules allow them.")).toHaveLength(1);
  });

  it("leaves the servers note out when there are no servers", () => {
    section({ config_source: "mine", loaded: { ...report, mcp_servers: [] } });
    expect(screen.queryByText(/Agents can call these servers/)).toBeNull();
    expect(screen.queryByText("MCP servers")).toBeNull();
  });

  it("shows the first 8 names of a long group, then all of them with Show all and back with Show fewer", async () => {
    const user = userEvent.setup();
    section({ config_source: "mine", loaded: report });
    expect(names("Skills")).toHaveTextContent(/^deploy, review-pr, changelog, db-migrate, release-notes, simplify, deep-research, claude-api$/);

    const all = screen.getByRole("button", { name: "Show all 11" });
    expect(all).toHaveAttribute("aria-expanded", "false");
    expect(all).toHaveAccessibleDescription("Skills 11");
    await user.click(all);
    expect(names("Skills")).toHaveTextContent(skills.join(", "));
    const fewer = screen.getByRole("button", { name: "Show fewer" });
    expect(fewer).toHaveAttribute("aria-expanded", "true");
    await user.click(fewer);
    expect(names("Skills")).not.toHaveTextContent("security-review");
    // Short groups have no button.
    expect(screen.getAllByRole("button")).toHaveLength(1);
  });

  it("is operable by keyboard", async () => {
    const user = userEvent.setup();
    section({ config_source: "mine", loaded: report });
    await user.tab();
    expect(screen.getByRole("button", { name: "Show all 11" })).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("button", { name: "Show fewer" })).toHaveFocus();
  });

  it("makes control characters in names visible", () => {
    section({
      config_source: "mine",
      loaded: {
        skills: ["evil\u001b[2Jskill"],
        agents: [],
        plugins: [],
        mcp_servers: [{ name: "srv‮name", origin: "user", state: "other", status: "starting up\u001b" }],
      },
    });
    expect(screen.getByText("evil␛[2Jskill")).toBeInTheDocument();
    expect(screen.getByText("srv<U+202E>name")).toBeInTheDocument();
    expect(screen.getByText("starting up␛")).toBeInTheDocument();
  });

  it("says the CLI's own words for a state the core did not recognize, and disabled", () => {
    section({
      config_source: "mine",
      loaded: {
        skills: [],
        agents: [],
        plugins: [],
        mcp_servers: [
          { name: "a", origin: "user", state: "other", status: "starting" },
          { name: "b", origin: "user", state: "disabled", status: "disabled" },
          { name: "c", origin: "user", state: "other", status: "" },
        ],
      },
    });
    expect(screen.getAllByRole("listitem").map((item) => item.textContent)).toEqual(["astarting", "bdisabled", "cunknown"]);
  });

  it("says so when a Mine agent reported nothing at all", () => {
    section({ config_source: "mine", loaded: { skills: [], agents: [], plugins: [], mcp_servers: [] } });
    expect(screen.getByText("The agent reported nothing loaded")).toBeInTheDocument();
  });
});
