# PRD - Briareu

Briareu is a local-first desktop app (Tauri + Rust + React) where a leader agent splits a coding task and delegates the parts to worker agents (Claude Code, Codex and other CLIs), each in its own git worktree. Every worker's output is recorded in one event log, and the UI turns that log into a live delegation graph, a board, a timeline and a replay: who is doing what, what it costs and what changed in the code.

- **Original:** Portuguese draft by Pedro, 2026-11-06. This file replaced it; the draft was removed from the repository on 2026-11-10.
- **Revision 2026-11-07:** translated to English, technical facts corrected after the validation (`docs/concepts/agent-cli-contracts.md`), and focus adjusted to "observable orchestration" after the market review (`docs/concepts/market-landscape.md`).

## Problem

Running several coding agents in parallel today means several terminal windows and a lot of manual coordination:

- **Coordinating:** splitting the task, writing a brief per agent and merging the results is human work.
- **Seeing:** there is no view of the whole; to know who is stuck or done you check terminal by terminal.
- **Controlling cost:** tokens and spend are scattered across CLIs, and nothing stops the most expensive model from doing a trivial task.
- **Avoiding conflicts:** two agents editing the same repository step on each other.
- **Learning:** orchestration patterns (orchestrator-workers, parallel fan-out, evaluator-optimizer) stay abstract until you watch them happen.

## Positioning

The space is crowded (Alethe, Orchestrator.inc, Bernstein, Agor, and first-party features in Claude Code, Codex and Cursor; see `docs/concepts/market-landscape.md`). Briareu's angle is **observable orchestration**:

- **The event log is the product.** Every line every CLI prints is stored raw and normalized into canonical events. The graph, the board, the timeline, the replay and the cost numbers are all views over that one log.
- **The leader is a client, not a privileged process.** It acts only through typed MCP tools, the same orchestrator API the UI uses, so every decision is visible and controllable.
- **Hard limits, not dashboards only.** Budgets and concurrency are enforced by the orchestrator, across providers.

The primary goal remains learning multi-agent patterns and daily personal use, not a commercial product.

## Principles

- **Independent.** Briareu depends on no external service to work: no Briareu servers, no accounts, no hosted API, no content fetched at run time. Everything it does (orchestrating, recording, showing, replaying) works with the network off. The only traffic is what each agent CLI sends to its own model provider.
- **Offline-capable orchestration.** Agents backed by local models must be first-class, so a whole orchestration can run with no internet. Cloud agents (Claude Code, Codex with hosted models) are one option among others, not a requirement.
- **Simple installation.** One installer per OS for the desktop app, or one self-contained binary for a server or a terminal-only machine. No Docker, no Node runtime, no database server, no separate service to set up. The only prerequisites are git and the agent CLIs the user wants to orchestrate (plus the system WebView on Linux, which the Linux packages declare).

## Target users

The primary user is the author: a developer learning to build agents who already uses Claude Code daily.

| Persona | Context | Needs |
| --- | --- | --- |
| Developer learning agents | Uses Claude Code, wants to understand multi-agent work in practice | See orchestration happen and tinker with it |
| Developer with several CLIs | Has Claude Code and Codex installed with their own accounts | Use both on one task without switching terminals |
| Cost-conscious developer | Pays per use or has limited quotas | Expensive model only for planning and review; execution on cheaper workers |

## Goals

1. Leader-to-workers orchestration using real CLIs, starting with Claude Code and Codex, each worker in its own git worktree.
2. One append-only event log per orchestration: raw CLI lines plus canonical events, persisted locally and replayable.
3. Live views over the log: delegation graph, board of worker cards and timeline, with status, tokens, cost and diff per worker.
4. Provider-agnostic: each CLI plugs in through an adapter that launches the process and translates its JSON output into canonical events.
5. Human in control: approve the plan, pause, cancel, reassign, and accept or reject each diff.
6. Local or remote: orchestrations run on the local machine or on the user's own servers (for example a VPS with Claude Code installed), where workers keep running while the laptop is closed.
7. Any interface: the desktop app, a terminal UI (TUI) and a web UI are all clients of the same core service, so the same orchestration can be watched and controlled from any of them, even at the same time, and closing an interface never stops the workers.

## Non-goals

- Full terminal, project and layout manager.
- Code editor or IDE.
- Managing the CLIs' MCP servers and skills.
- Cloud sync, accounts or multi-user use. Remote mode means the user's own servers reached over their own SSH access, not a hosted service. The web UI serves the same single user, on loopback, through an SSH tunnel when remote.
- Observing sessions that run outside the app (phase 4 at the earliest).
- A commercial product, hosted service or telemetry.

## Success criteria

| Metric | v1 target |
| --- | --- |
| Time from install to first orchestration | < 10 min |
| Latency from worker event to screen | < 300 ms |
| Concurrent workers without UI lag | >= 8 |
| Idle app memory | < 150 MB |
| Providers as worker | Claude Code + Codex |
| Own use | 10 real tasks orchestrated, >= 50% of diffs accepted |
| Replay fidelity | A finished orchestration replays to the same board, graph and totals as when it ran live |
| Offline | With the network off, an orchestration of local-model workers runs end to end, and every feature of Briareu itself works |
| Installation | One installer (desktop) or one binary (server, terminal), no other setup step besides installing git and an agent CLI |

## Key user flows

### Flow: "Implement feature X"

1. The user describes the goal, picks the repository and a playbook.
2. The leader may ask clarifying questions, then proposes 4 subtasks with providers and dependencies; the user approves or edits the plan.
3. Workers run in parallel in their own worktrees, on branches taken from the orchestration branch; the leader accepts each result into it and answers the workers' questions. The graph lights up as each one progresses.
4. The leader runs the checks and delivers a final summary; the user approves it (and merges the orchestration branch) or asks for changes, which the leader turns into a replan.

### Flow: "Cheap first"

1. A playbook sends simple subtasks (tests, docs) to a cheaper worker and reserves the expensive model for the plan and the review.
2. The board shows cost per worker and the orchestration total against its budget.

### Flow: "Something got stuck"

1. A card turns red or stops progressing.
2. The user opens the worker's stream, cancels it and reassigns the subtask to another provider.

### Flow: "Review the result"

1. Diffs per worker side by side.
2. Accept (merge the worktree) or request changes, which resumes the same worker session with the feedback.

### Flow: "Run it on my server"

1. The user adds a host (an SSH destination such as `vps`) once; Briareu connects through the user's own SSH keys and config.
2. They create an orchestration on that host, against a repository that lives there; workers run on the server with the server's CLIs and accounts.
3. They close the laptop. Later they reopen the app, reconnect, and see everything that happened meanwhile, replayed from the server's event log.

### Flow: "Understand a pattern"

1. Run an evaluator-optimizer playbook.
2. Replay it step by step from the event log.

## Scope

Requirements, prioritized. Phases are each usable on their own: first workers with hand-written subtasks, then the automatic leader, then fine control.

| ID | Requirement | Priority | Phase |
| --- | --- | --- | --- |
| O1 | Create an orchestration: goal, repository and playbook | P0 | 1 |
| O2 | Hand-written subtasks dispatched to workers (no leader) | P0 | 1 |
| O3 | Workers in isolated git worktrees, in parallel, with a concurrency limit | P0 | 1 |
| O4 | Board of worker cards: status, provider, model, time, tokens, cost, last step | P0 | 1 |
| O5 | Worker panel: event stream (messages, commands, tool calls, changed files) | P0 | 1 |
| O16 | Append-only event log in SQLite: raw lines plus canonical events | P0 | 1 |
| O6 | Leader via MCP: generates the plan (subtasks, provider, dependencies) for the user to approve or edit | P0 | 2a |
| O7 | Live graph leader -> workers, with dependencies and status by color | P0 | 2a |
| O26 | The leader coordinates the run: answers workers' questions, passes the ones it cannot answer to the user, asks the user clarifying questions, takes free messages from the user at any time; every replan needs the user's approval | P0 | 2a |
| O27 | Orchestration branch: workers start from it, accepted results are merged into it, dependent subtasks start after their dependencies are in it | P0 | 2a |
| O28 | Final review: the leader runs the allowlisted checks and delivers a summary; the user approves (worker worktrees cleaned up, optional merge into their branch) or requests changes | P0 | 2a |
| O8 | Diff review per worker: accept (merge), reject or request changes | P0 | 3 |
| O9 | Controls: pause, cancel, reassign to another provider, rerun with an edited brief | P1 | 3 |
| O10 | Budget per orchestration with automatic stop | P1 | 3 |
| O11 | Timeline (Gantt) with parallelism and critical path | P1 | 3 |
| O12 | Saved playbooks in YAML: rules by task type, cost and quota | P1 | 3 |
| O13 | Conflict detection between worktrees before merging | P2 | 3 |
| O14 | History and replay of past orchestrations | P1 | 3 |
| O15 | Import Claude Code sessions run outside the app (JSONL transcripts) | P2 | 4 |
| O17 | Core API independent of the transport: commands plus an event stream that resumes from a sequence number; the UI uses nothing else | P0 | 1 |
| O18 | Remote hosts: run the core as a service on a server (`briareu serve`) and connect any interface to it over SSH; switch between local and remote hosts | P1 | 2.5 |
| O20 | The core always runs as a service, locally too; the desktop app starts or attaches to the local service, and several interfaces can attach to one service at the same time | P1 | 2.5 |
| O21 | Terminal UI (TUI): board, worker panel, event stream and controls in the terminal, as a client of the core service, usable over SSH and tmux | P1 | 2.5 |
| O22 | Web UI: the React interface in a browser, served by the core service on loopback with a token, reached through an SSH tunnel when remote | P2 | 2.5 |
| O23 | Offline orchestration: at least one supported worker and leader agent runs on local models with no internet (which CLI is an open question) | P1 | 2b |
| O29 | Choose the leader per orchestration among the agent CLIs that have an adapter and can use Briareu's tools (2a offers the choice with Claude Code only) | P1 | 2b |
| O30 | Agents and integrations screen: detect the agent CLIs, show whether each is signed in through the CLI's own status command, guide installation and sign-in (each CLI keeps its own subscription and credentials), local model servers, and later the user's knowledge sources over MCP | P1 | 2b |
| O31 | Local profiles: several profiles on one computer, each with its own orchestrations, settings and integrations, and optionally its own agent CLI configuration directories so different subscriptions stay apart; a profile picker at startup when there is more than one; no server and no password (a profile is not a security boundary; OS users are) | P2 | after 2a |
| O25 | Interface languages: English, Brazilian Portuguese, Spanish and French in the desktop and web UI, defaulting to the system language with a manual choice kept by the app; numbers, dates and costs formatted per language | P2 | after 1 |
| O24 | Simple installation: desktop installers per OS that work offline and contain everything (the core service included), a single self-contained `briareu` binary for servers and terminals (CLI, TUI, service, embedded web UI), and a first-run check that reports missing git or agent CLIs | P1 | 3 |
| O19 | See and manage Claude Code sessions running on a host outside Briareu (local or remote) | P2 | 4 |

Changes from the original draft: O16 is new (the log is the foundation of every view), and O14 moved from phase 4 to phase 3 because replay reads the same log the timeline does. O17 to O19 were added on 2026-11-07 for remote mode: phase 1 lays the transport-independent API (O17) so the remote phase adds a transport instead of a rewrite. O20 to O22 were added the same day for multiple interfaces: every interface is a client of one core service, which turns phase 2.5 into "Service and clients" (TUI first, web right after). O23 and O24 were added the same day with the Principles section: independence, offline orchestration and simple installation. O25 (interface languages) was added the same day for a phase after phase 1; phase 1 ships English copy written so it can be translated later. On 2026-11-08, after phase 1 was validated, phase 2 was split into 2a (the whole leader experience with Claude Code) and 2b (more agents: Codex, local models, other CLIs as leader), and O26 to O29 were added from the phase 2a decisions; the leader now accepts each worker's result into the orchestration branch, so O8 in phase 3 becomes the user's own diff review on top of it. Later that day, from the UI design review: O30 (agents and integrations screen) and O31 (local profiles, no accounts or server) were added, and the Gemini CLI joined phase 2b next to Codex.

| Phase | Contents | Plan | Spec | Status |
| --- | --- | --- | --- | --- |
| 1 - Workers | O1-O5, O16, O17 | `docs/plans/2026-11-07-phase-1-workers-plan.md` | `docs/specs/2026-11-07-phase-1-workers-design.md` | Implemented 2026-11-08 |
| 2a - Leader | O6, O7, O26, O27, O28 (Claude Code only) | `docs/plans/2026-11-08-phase-2a-leader-plan.md` | `docs/specs/2026-11-08-phase-2a-leader-design.md` | In progress: spec steps 1-19 built (core, MCP server, `briareu lead`, plan review in the app); questions, final review and merge in the app, the graph, the example and the end-to-end check left |
| 2b - More agents | O23, O29, O30, Codex and Gemini CLI adapters (split into a separate multi-provider plan if supporting many providers proves too big) | not written yet | not written yet | Not started |
| 2.5 - Service and clients | O18, O20, O21, O22 (TUI before web) | not written yet | not written yet | Not started |
| 3 - Control | O8-O14, O24 | not written yet | not written yet | Not started |
| 4 - Ecosystem | O15, O19, adapter plugins | not written yet | not written yet | Not started |

Starting without a leader is deliberate: phase 1 forces solving the hardest parts (launching CLIs, reading the stream, isolating worktrees, showing everything live), and the phase 2a leader becomes just another client of the orchestrator. Each phase should ship with an example task in `examples/` for its orchestration pattern. Dates stay open, at the pace of a personal project.

## Constraints and open questions

See `CONSTRAINTS.md` for hard limits and `OPEN_QUESTIONS.md` for unresolved decisions. The architecture is described in `docs/concepts/architecture.md`.
