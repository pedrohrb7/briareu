import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import type { UserConfigNotes } from "../../bindings/UserConfigNotes";
import { MineWarning } from "./MineWarning";

const NOTHING: UserConfigNotes = {
  left_out: [],
  left_out_more: 0,
  local_settings_load: true,
  isolated_agents: [],
  isolated_agents_more: 0,
};

describe("MineWarning", () => {
  it("says what the configuration decides, and what Briareu still refuses", () => {
    render(<MineWarning notes={null} gitRemotes={false} />);
    expect(screen.getByText("Your whole configuration loads with the same permissions as your terminal")).toBeInTheDocument();
    expect(screen.getByText(/Your permission rules add to this orchestration's allowlist/)).toBeInTheDocument();
    expect(screen.getByText(/Your hooks run in every agent/)).toBeInTheDocument();
    expect(screen.getByText(/Your sandbox settings add their paths/)).toBeInTheDocument();
    expect(screen.getByText(/Every agent reads and writes your auto memory/)).toBeInTheDocument();
    expect(screen.getByText(/A permission mode in your settings does not apply/)).toBeInTheDocument();
    expect(screen.getByText(/add to every agent's context/)).toBeInTheDocument();
  });

  it("names the connectors and says MCP tools run only where the permission rules allow them", () => {
    render(<MineWarning notes={null} gitRemotes={false} />);
    const item = screen.getByText(/claude\.ai connectors included/);
    expect(item).toHaveTextContent("Agents can call a server's tools only where your own permission rules allow them");
  });

  it("words the refusals by the git remotes switch", () => {
    const { rerender } = render(<MineWarning notes={null} gitRemotes={false} />);
    expect(screen.getByText(/reach beyond an agent's folder/)).toBeInTheDocument();
    rerender(<MineWarning notes={null} gitRemotes />);
    expect(screen.queryByText(/reach beyond an agent's folder/)).not.toBeInTheDocument();
    expect(screen.getByText(/aimed at another folder or branch/)).toBeInTheDocument();
  });

  it("always warns about a hook that rewrites a git command", () => {
    render(<MineWarning notes={null} gitRemotes={false} />);
    expect(screen.getByText(/rewrites a git command is caught after the command runs once/)).toBeInTheDocument();
  });

  it("uses the generic sentence for what does not load until the repository is checked, or when nothing was found", () => {
    const { rerender } = render(<MineWarning notes={null} gitRemotes={false} />);
    expect(screen.getByText(/Files you have not committed, and CLAUDE\.md files above this folder/)).toBeInTheDocument();
    expect(screen.queryByText(/Here Claude Code keeps local settings/)).not.toBeInTheDocument();
    rerender(<MineWarning notes={NOTHING} gitRemotes={false} />);
    expect(screen.getByText(/Files you have not committed/)).toBeInTheDocument();
  });

  it("lists the files left out, in readable form, with the count beyond the list", () => {
    render(
      <MineWarning
        notes={{ ...NOTHING, left_out: ["CLAUDE.local.md", "dir/‮evil.md"], left_out_more: 4 }}
        gitRemotes={false}
      />,
    );
    expect(screen.getByText("These files are not in the agents' copies, so they do not load:")).toBeInTheDocument();
    expect(screen.getByText("CLAUDE.local.md")).toBeInTheDocument();
    expect(screen.getByText("dir/<U+202E>evil.md")).toBeInTheDocument();
    expect(screen.getByText("and 4 more")).toBeInTheDocument();
    expect(screen.queryByText(/Files you have not committed/)).not.toBeInTheDocument();
  });

  it("adds the local settings line only where they do not load", () => {
    const { rerender } = render(<MineWarning notes={{ ...NOTHING, local_settings_load: false }} gitRemotes={false} />);
    expect(screen.getByText(/so your \.claude\/settings\.local\.json does not load/)).toBeInTheDocument();
    rerender(<MineWarning notes={NOTHING} gitRemotes={false} />);
    expect(screen.queryByText(/settings\.local\.json/)).not.toBeInTheDocument();
  });

  it("lists the subagents Briareu refuses, then says plugin agents are refused the same way", () => {
    const { rerender } = render(<MineWarning notes={null} gitRemotes={false} />);
    expect(screen.getByText("Plugin agents that ask for one are refused the same way.")).toBeInTheDocument();
    expect(screen.queryByText(/ask for their own worktree/)).not.toBeInTheDocument();
    rerender(<MineWarning notes={{ ...NOTHING, isolated_agents: ["db-expert", "reviewer"], isolated_agents_more: 2 }} gitRemotes={false} />);
    expect(screen.getByText(/These subagents ask for their own worktree, so Briareu refuses them in this orchestration:/)).toBeInTheDocument();
    expect(screen.getByText("db-expert")).toBeInTheDocument();
    expect(screen.getByText("reviewer")).toBeInTheDocument();
    expect(screen.getByText("and 2 more")).toBeInTheDocument();
    expect(screen.getByText(/Plugin agents that ask for one are refused the same way\./)).toBeInTheDocument();
  });
});
