# Market landscape

Tools that overlap with Orquestra, what they cover and where Orquestra differs. Update in place when the landscape changes.

Last reviewed: 2026-11-07 (GitHub status read that day; anything not confirmed is marked unverified).

## Independent tools

| Tool | Stack | License | Overlap | Where Orquestra differs | Status |
|---|---|---|---|---|---|
| Alethe | Tauri, Rust, React, xterm.js | AGPL-3.0 | Nearly all: a lead skill hands briefs to Claude, Codex, Antigravity and Kimi workers in waves; board cards with status, cost, tokens and diff; worktrees; playbooks that switch models by budget, quota or price | Typed MCP control plane instead of a skill plus script; live dependency graph, Gantt and replay; hard budget stop | Very active, about 1.1k stars, early public release |
| Orchestrator.inc (formerly ComposioHQ/agent-orchestrator) | TS/Go, desktop and mobile | Apache-2.0 | Planner starts one worker per worktree, 35+ agents, kanban lanes, CI and review feedback goes back to the worker | Graph, timeline and cost tracking (not mentioned) | Very active, about 14.2k stars |
| Bernstein | Python, TUI and web | Apache-2.0 | One LLM planning call builds a task DAG run by a deterministic scheduler; worktrees; 54 adapters; model per role; replay journal; cost line | Leader works over MCP; visual DAG and Gantt | Active, about 1.2k stars, solo maintainer |
| Agor (preset-io) | TS, FeathersJS, React Flow | BUSL-1.1 | 2D canvas of sessions with fork/spawn trees; agents spawn sessions over MCP; token and cost per prompt | Dependency DAG of one run plus Gantt, budgets, playbooks; open source | Active, about 1.5k stars |
| Vibe Kanban | Rust, TS/React | Apache-2.0 | Worktrees, 10+ CLIs, diff with inline comments, MCP server | No leader that splits tasks; no graph, timeline or cost tracking found | Bloop shut down 2026-04-10; community-run, sparse commits |
| Conductor | Native Mac app | Proprietary | Parallel Claude Code, Codex, Cursor and OpenCode in worktrees; diff and PR flow | Linux, open source, orchestration | Joining Meta (announced 2026-11-04); single source, unverified |
| Nimbalyst (formerly Crystal) | Electron, TS | MIT | Session board, worktrees, diff review | No planner, no graph | Active, about 2.0k stars; Crystal deprecated |
| Claude Squad | Go TUI on tmux | AGPL-3.0 | Parallel sessions in worktrees | No orchestration | About 8.7k stars, last push 2026-08 |
| Sculptor (Imbue) | Python, Electron, Docker | MIT | Parallel agents in isolated containers | Planner, multiple providers | Research preview |
| Container Use (Dagger) | Go MCP server | Apache-2.0 | Container plus branch per agent | A possible isolation backend rather than a competitor | Experimental |

Closed in 2026: Terragon (cloud background agents), Vibe Kanban's company, Google Jules (folding into Antigravity), and Conductor's cloud. Others worth a look: Emdash, Paradev (formerly Superset), coder/xum, ccswarm.

## First-party features

- **Claude Code:** agent teams (lead plus teammates, shared task list with dependencies, mailbox; experimental, Claude only, interactive only, one team per session), `claude agents` (background sessions with automatic worktrees), `-w/--worktree`, the desktop app (parallel sessions, diff comments that become revisions, merge when ready; Linux in beta), Projects (coordinator chat with cloud threads and usage per thread).
- **Codex:** subagents (worker and explorer roles, up to 6 threads by default) and an app with parallel worktree threads and diff review (reportedly folded into the ChatGPT desktop app; unverified).
- **Cursor 3:** an Agents Window across local, worktree, cloud and SSH, plus best-of-n across models.
- **GitHub Copilot Agent HQ:** assign and track Copilot, Claude and Codex in parallel; cloud and PR-centric, paid tiers.

## Open angles

1. **Live DAG, Gantt and replay together** over one normalized log across Claude Code and Codex. No tool found does all three.
2. **Typed MCP leader tools with enforced budgets and routing:** hard caps that stop workers, and YAML playbooks that route across providers.
3. **Review loop back to the same worker:** "request changes" resumes that worker's session (`--resume`, `codex exec resume`), and merges follow dependency order. Linux-first.

4. **The user's own servers over SSH** (added 2026-11-07): one app drives local and remote hosts, any provider, with workers that outlive the laptop session. Claude Code's own remote options (cloud sessions, Remote Control) are Claude-only and Anthropic-hosted. Independent tools were not reviewed for this angle yet; check before treating it as a differentiator.

## Threats

- **Alethe** has the same stack and concept and is moving fast. Fine for a learning project; contributing there remains an option.
- **First-party features** (agent teams, Projects, workflows) may leave preview, though they stay single-provider.
- **Churn:** standalone orchestrators are hard to sustain commercially, which matters less for a personal project.
- **CLI changes:** flags and formats change (Codex removed `--full-auto`), and `--bare` may become the default for `claude -p` (`OPEN_QUESTIONS.md`).
