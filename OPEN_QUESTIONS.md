# Open Questions - Orquestra

## Open

### Which wire protocol connects the interfaces to the core service?

- **Status:** open, decide before phase 2.5
- **Owner:** Pedro
- **Context:** the core always runs as a service (`orquestra serve`), locally and remotely, and every interface is a client (resolved below). The messages are the `orquestra_core::api` types (`ApiRequest`, `ApiResponse`, `StreamMessage`); this question is only about how they travel. Native clients (desktop, TUI, CLI) can use a byte stream; a browser can only use HTTP and WebSocket.
- **Options:**
  - Native clients: JSON-RPC over the service's Unix socket locally, and over the stdin/stdout of `ssh <host> orquestra attach` (a small relay into the remote socket) remotely. Uses the user's SSH config as is (jump hosts, agents), like git over SSH.
  - Native clients: JSON-RPC over a Unix socket forwarded with `ssh -L` (stream-local forwarding), which some servers disable.
  - Browser: the same JSON messages over a WebSocket on the service's loopback web server; remotely through `ssh -L`.
- **Leaning:** JSON-RPC over the Unix socket and the `ssh <host> orquestra attach` relay for native clients, and the same messages over WebSocket for the browser, so there is one message format and two framings.

### How is the core service started, kept alive and kept compatible with its clients?

- **Status:** open, decide before phase 2.5
- **Owner:** Pedro
- **Context:** workers must survive the laptop disconnecting and the interfaces closing, so the service outlives every client, locally (the desktop app starts or attaches to it) and remotely (it outlives SSH sessions). Clients and the service can be different versions.
- **Options:**
  - A user service (systemd user unit, runit) installed by a command such as `orquestra serve --install`.
  - Started on demand by `orquestra attach` and detached.
  - A protocol version handshake on connect, refusing incompatible versions with a clear message.
- **Leaning:** start on demand plus an optional user service, and a version handshake from day one. Locally the desktop app starts the service itself (same binary, no admin rights, nothing to install separately), per the installation principle.

### How does the web UI authenticate, and how is it served?

- **Status:** open, decide before the web client (phase 2.5, after the TUI)
- **Owner:** Pedro
- **Context:** a browser cannot use the Unix socket or SSH, so the service runs a small web server on loopback. On a shared machine other local users can reach a loopback port, so a token is needed.
- **Options:**
  - A random token created at each service start, printed by `orquestra web` as a URL to open (`http://127.0.0.1:<port>/#token=...`), sent on every request; the server also checks `Origin` and `Host`.
  - The built frontend embedded in the service binary versus served from the installed app's files.
- **Leaning:** per-start token in the URL fragment, origin and host checks, and the frontend embedded in the binary so the service is self-contained on a server.

### What do several clients on one service need from the core?

- **Status:** open, decide before phase 2.5
- **Owner:** Pedro
- **Context:** the event log and cursors already let any number of clients see the same state. Commands from two clients can race (two cancels of one worker already resolve to one success and one conflict).
- **Options:**
  - Record which client issued each command (client name in the log entry), for the worker panel and the replay.
  - Nothing beyond what the core already does.
- **Leaning:** record the client name on commands; no locking between clients.

### Which agent CLI makes offline orchestration possible?

- **Status:** open, decide before the phase 2b plan
- **Owner:** Pedro
- **Context:** the principles (`PRD.md`) require orchestrations that run with no internet, so at least one supported agent must work with local models (for example through Ollama or LM Studio) and offer a non-interactive mode with a machine-readable stream, like `claude -p --output-format stream-json`. Not researched yet.
- **Options:**
  - Codex CLI with its local-model mode (`--oss`), which phase 2 adds anyway as a cloud worker; to verify with `codex exec --json`.
  - Another open agent CLI that supports local models (candidates to evaluate: OpenCode, aider, Goose and similar).
  - Claude Code pointed at a local model server through its base URL setting; to verify, and only if tool use works well enough.
- **Leaning:** research the candidates (headless JSON output, tool use quality with local models, license, maintenance) before writing the phase 2 plan; prefer the Codex adapter if its local mode passes, since it is built in phase 2 anyway.

### How are the installers built so they install offline?

- **Status:** open, decide before the first release (O24)
- **Owner:** Pedro
- **Context:** the installation principle asks for one installer that works without internet. Tauri's Windows installer can either download the WebView2 runtime (bootstrapper, needs internet on machines without it) or embed it (offline installer, about 130 MB larger). Linux packages depend on the system WebKitGTK. Servers want one binary.
- **Options:**
  - Windows: offline installer embedding WebView2, or bootstrapper plus a separate offline build.
  - Linux: `.deb` and `.rpm` declaring the WebKitGTK dependency, plus an AppImage.
  - Servers and terminals: a statically linked `orquestra` binary (musl on Linux) with the web UI embedded, published next to the installers.
- **Leaning:** offline Windows installer, `.deb`, `.rpm` and AppImage, and a static `orquestra` binary per platform.

### How is the interface translated (PRD O25)?

- **Status:** open, decide when O25 is scheduled (after phase 1)
- **Owner:** Pedro
- **Context:** the desktop and web UI will offer English, Brazilian Portuguese, Spanish and French. Phase 1 ships English only, with copy written to be externalized later (whole-sentence strings, explicit plurals, formatting through `src/lib/format.ts`, no copy in store or lib logic).
- **Options:**
  - A small typed module: English as the source of truth, the other languages typed against it so a missing key fails the TypeScript build; plurals through `Intl.PluralRules`; numbers, dates and costs through `Intl` with the active locale. No dependency, works offline.
  - A library (i18next with react-i18next, or FormatJS with ICU messages): more features, more weight.
  - Default language from the system, a manual choice kept per client (the web UI and the desktop app each remember their own); the CLI stays English; native dialogs written by the Rust shell follow the UI's language; field errors from the core get a code so the UI can show them translated.
- **Leaning:** the typed module, system default with a manual choice, CLI in English.

### How will Claude Code workers authenticate if `--bare` becomes the default for `-p`?

- **Status:** open, watch
- **Owner:** Pedro
- **Context:** the Claude Code docs say `--bare` will become the default for `-p`, and bare mode ignores subscription OAuth (only `ANTHROPIC_API_KEY` or `apiKeyHelper`). That would turn subscription use into per-token billing.
- **Options:**
  - Long-lived token from `claude setup-token`.
  - API key per worker, with cost tracking already in place.
  - A flag that opts out of bare mode, if one ships.
- **Leaning:** track Claude Code release notes; decide when the change is announced.

### Show a real terminal (PTY) per worker, or only the event stream?

- **Status:** open
- **Owner:** Pedro
- **Context:** workers run non-interactively (`-p`), so there is no TUI to show. The raw lines are already stored.
- **Options:**
  - Event stream plus a raw-lines view.
  - xterm.js over a PTY.
- **Leaning:** event stream plus raw lines; a PTY adds nothing for non-interactive runs.

### Merge always manual, or automatic when tests pass?

- **Status:** open, decide before phase 3
- **Owner:** Pedro
- **Options:**
  - Always manual.
  - Automatic when the worker's checks pass, with undo.
- **Leaning:** manual in v1.

### Playbooks as hand-edited YAML, or with a visual flow editor?

- **Status:** open, decide before phase 3
- **Owner:** Pedro
- **Leaning:** YAML first; a visual editor only if YAML proves painful.

### License

- **Status:** open
- **Owner:** Pedro
- **Context:** no license file exists yet. The name was decided on 2026-11-09 (Resolved, "Final name").
- **Options:**
  - MIT.
  - Apache-2.0 (explicit patent grant).

### How do external tools consume finished orchestrations?

- **Status:** open; proposed resolution in `docs/plans/2026-11-08-context-providers-plan.md` (rule 19: the public API only), resolved when that plan is approved
- **Owner:** Pedro
- **Context:** the other direction: users who want results (summaries, replans, failures, cost and acceptance per model) in their own systems. Orquestra must not push anything to any service. Explainer: `docs/concepts/context-providers.md`, "Results for external tools".
- **Options:**
  - Read through the public API only: `orquestra list`, `show` and `log` with `--json` today, the core service's event stream from phase 2.5.
  - A post-completion hook: a user-configured command run with the orchestration's summary as JSON on stdin.
- **Leaning:** the public API only, since its JSON is the API's own types (the generated bindings are the contract); a hook only if polling proves awkward.

## Resolved

### Final name

- **Decision:** Briareu, after the hundred-handed giant of Greek myth ("a hundred arms, one mind": the orchestrator is the mind, the agents are the arms). "Orquestra" was a codename. The bundle identifier becomes `dev.briareu.desktop`, without a data migration. The brand identity (logo, palette, fonts, voice) comes from a Design System artifact made on claude.ai, and its palette becomes a second color theme (Briareu, the default) next to today's (Quiet).
- **Date:** 2026-11-09
- **Rationale:** no release exists yet, so renaming now costs only development data. Two deliveries: the rename touches the core, the CLI and CI, while the brand touches only the UI. UI copy stays in English until O25.
- **Promoted to:** `docs/plans/2026-11-09-briareu-rename-plan.md`, `docs/plans/2026-11-09-briareu-theme-plan.md`.

### How do agents use the user's own knowledge sources (context providers)?

- **Decision:** a gateway. Orquestra connects to each user-configured provider as an MCP client and offers the allowed tools on its own MCP server, per role, prefixed with the provider's name. Agents only ever see Orquestra's server. Agnostic both ways: Orquestra knows nothing about what a provider is or contains, and it authenticates to a provider like any MCP client, with the credential from its configuration, without depending on how the provider authorizes it. Still open for the phase plan: where the configuration lives, the default roles, limits and the per-provider timeout.
- **Date:** 2026-11-08
- **Rationale:** the provider's token never reaches an agent process; the allowlist is enforced at `tools/list`, so agents never see tools they cannot call; every call is an orchestrator log entry; it works for every adapter that can reach Orquestra's server; nothing in phase 2a changes (`McpAttachment` stays single). Rejected: direct attachment (the token lands in each agent's config file, disallowed tools still appear and are denied, each adapter needs a list of attachments and its own permission syntax) and no integration (the user copies knowledge into goals by hand).
- **Promoted to:** `docs/concepts/context-providers.md`.

### How does the leader's MCP server reach the running app?

- **Decision:** a Streamable HTTP MCP endpoint inside the core (not in `src-tauri`), built with `rmcp` and `axum`, bound to 127.0.0.1 on a port the OS chooses, with one bearer token per agent run, passed to each agent through a generated `--mcp-config` file.
- **Date:** 2026-11-08
- **Rationale:** one process and nothing extra to ship; living in the core lets the headless CLI and the phase 2.5 service host leaders unchanged; Claude Code's HTTP MCP config with a header was verified with the isolation flags. Rejected: a stdio sidecar binary forwarding over a local socket (one more binary, and the token problem moves to the socket).
- **Promoted to:** `docs/specs/2026-11-08-phase-2a-leader-design.md` (section 4).

### Phase 2a product decisions

- **Decision:** after phase 1 was validated, phase 2 was split into 2a (the whole leader experience with Claude Code) and 2b (Codex, local-model agents, other CLIs as leader). For 2a:
  1. Scope: the leader plans, the user approves the plan, and the leader then coordinates the run: it accepts results, handles questions and reviews the result.
  2. Approval: the user approves the plan and every replan (any change to the approved plan or work outside it). Without approval the leader only accepts results, answers questions, asks the user, cancels stuck workers and requests checks.
  3. Branches: one orchestration branch per orchestration. Each worker branches from its latest commit when it starts, accepted results are merged into it, and dependent subtasks start after their dependencies are in it, so they see that code.
  4. Questions: workers ask the leader; the leader answers or passes the question on to the user. The leader may also ask the user clarifying questions before planning.
  5. Leader choice: any agent CLI with an adapter that can use Orquestra's tools, chosen per orchestration (2a offers Claude Code only).
  6. End: the leader runs the allowlisted checks and delivers a final summary; the user approves it (worker worktrees and branches removed, orchestration branch kept, optional merge into the user's branch when clean and conflict-free) or requests changes, which become a replan.
  7. The phase 1 manual mode stays as it is, next to the new mode with a leader.
  8. The user can send the leader a free message at any time until the orchestration ends, for information they forgot to give; anything that changes the plan still goes through a replan.
  9. The details the plan settled on its own were accepted with it: approved subtasks start on their own, a waiting worker keeps its slot, approval removes every worker branch, the merge needs a clean checkout of the base branch.
- **Date:** 2026-11-08
- **Rationale:** the user stays in control of what runs and of the final result, while the leader removes the work of splitting, sequencing and checking. One branch per orchestration makes dependent subtasks build on each other and surfaces conflicts early, one subtask at a time. Splitting the phase keeps 2a about the leader experience instead of adapters.
- **Promoted to:** `docs/plans/2026-11-08-phase-2a-leader-plan.md`, `PRD.md` (phase table, O26 to O29, flow "Implement feature X").

### Should the leader be a CLI (Claude Code + MCP) or a direct model API call?

- **Decision:** a CLI agent through the same adapters as the workers, connected to Orquestra's MCP server, so any agent with an adapter can lead, a local-model one included (phase 2b). No direct model API call.
- **Date:** 2026-11-08
- **Rationale:** it reuses the user's existing CLI accounts, is observed like any worker, and keeps the independence principle (`PRD.md`, Principles): a leader tied to a hosted API would break offline use. Rejected: a direct Messages API call with tool use (needs an API key and duplicates the agent loop).
- **Promoted to:** `docs/plans/2026-11-08-phase-2a-leader-plan.md` (rules 3 and 4), `PRD.md` (O29).

### Which interfaces control an orchestration, and where does the core run?

- **Decision:** three interfaces, all clients of the same core API: the desktop app, a terminal UI (TUI) and a web UI. The core always runs as a service (`orquestra serve`), locally too: the desktop app starts or attaches to the local service, several interfaces can attach to one service at the same time, and closing an interface never stops the workers. This lands in phase 2.5, renamed "Service and clients", with the TUI as the first new client and the web UI right after it. Phase 1 stays as specified (the desktop app runs the core in-process).
- **Date:** 2026-11-07
- **Rationale:** the data directory admits one process at a time (its lock), so two interfaces can only follow the same run through a shared service; the transport-independent API of phase 1 already makes every interface a client. The TUI fits the user's daily setup (SSH and tmux into a machine without a display). Rejected: the desktop app embedding the core with a service only for remote use (a TUI and the desktop could not follow the same local run, and closing the app would interrupt the workers).
- **Promoted to:** `PRD.md` (goal 7, O20 to O22), `CONSTRAINTS.md`, `docs/concepts/architecture.md`. Supersedes, from phase 2.5 on, the phase 1 rule that closing the app interrupts running workers: with a service, closing an interface only detaches it.

### Phase 1 product details left open by the spec

- **Decision:** the recommendations of `docs/specs/2026-11-07-phase-1-workers-design.md` (Open questions 6 to 11 and 13), accepted as a whole:
  1. The repository's own hooks (for example `post-checkout`) run during `git worktree add`, as they would for the user; a failing hook is a worktree error.
  2. Untracked, non-ignored files count as a dirty working tree (rule 4): they are missing from the base commit too.
  3. After a restart, queued workers also become `interrupted`, like running ones, so nothing starts spending on its own.
  4. Closing the app while workers run asks for confirmation, naming how many are running; confirming stops them (they become `interrupted`).
  5. No persisted drafts in phase 1: a new orchestration exists only in the form until Start.
  6. The board has five columns for the seven states: Queued, Running (`starting` and `running`), Succeeded, Failed, Stopped (`cancelled` and `interrupted`).
  7. Submodules are not initialized in worktrees; documented as a phase 1 limitation.
- **Date:** 2026-11-07
- **Rationale:** each favors the safe, predictable behavior for a first version (no unattended spending, no silently missing files, no data loss on close) and keeps phase 1 small. Each can be revisited in phase 3.
- **Promoted to:** `docs/plans/2026-11-07-phase-1-workers-plan.md` (addendum), the spec.

### How does Orquestra orchestrate agents on a remote server?

- **Decision:** the core runs as a daemon on the server (`orquestra serve`), owning that server's SQLite, worktrees and worker processes, and the desktop app connects to it through SSH. The daemon never listens on a network interface; it is reachable only through the user's SSH access. Remote mode is phase 2.5; phase 1 prepares for it with a transport-independent core API (PRD O17) and implements only the local transport.
- **Date:** 2026-11-07
- **Rationale:** workers keep running while the laptop sleeps, and reconnecting is a catch-up from the server's event log, which the log design already supports. SSH reuses the user's keys and config, so there are no open ports and no new authentication system. Rejected: launching workers through `ssh host claude ...` from a local core (workers die with the connection, and the laptop must stay on), and a web UI served by the server (leaves the desktop model, needs its own authentication).
- **Promoted to:** `PRD.md` (O17, O18), `CONSTRAINTS.md`, `docs/concepts/architecture.md`.

### How do workers run commands that need approval (tests, builds) without skipping permissions?

- **Decision:** a command allowlist per orchestration, passed to Claude Code as `--allowedTools` rules (for example `Bash(npm test:*)`). Anything else that would prompt is denied and shown on the worker's card. Approving prompts live from the UI (through `--permission-prompt-tool` on Orquestra's MCP server) comes in phase 2, with the MCP server.
- **Date:** 2026-11-07
- **Rationale:** verified with Claude Code 2.1.319: a command matching a rule runs; one outside the rules is denied immediately without blocking the run. The denial comes back three ways: a `tool_result` with `is_error: true`, a `tool_result_meta` entry with `permission_decision.decision: "reject"`, and an entry in the result's `permission_denials` with the command (fixture `permission_denied.jsonl`). Read-only commands such as `git status` and `ls` are allowed without a rule. A live approval UI would pull the MCP server into phase 1; `bypassPermissions` would let a worker do anything on the machine, not only in its worktree.
- **Promoted to:** `CONSTRAINTS.md`, `docs/plans/2026-11-07-phase-1-workers-plan.md` (rules 9a and 20), `docs/concepts/agent-cli-contracts.md`.

### How are Rust event types shared with the TypeScript frontend?

- **Decision:** `ts-rs` generates TypeScript for every type that crosses the bridge, into a generated folder in `src/` that is committed and never edited by hand. One hand-written module, `src/lib/bridge.ts`, wraps `invoke` and `listen` with those types; nothing else in the frontend calls Tauri directly. CI regenerates the types and fails when the committed files differ.
- **Date:** 2026-11-07
- **Rationale:** `ts-rs` 12.0.1 is stable and widely used; `tauri-specta` (2.0.0-rc.26, on `specta` 2.0.0-rc.28) has been a release candidate for about two years. Verified that `ts-rs` renders the canonical events correctly: the `kind`-tagged union, the `completed` variant wrapping `RunResult`, and `serde_json::Value` (feature `serde-json-impl`). Gotcha: `u64` becomes `bigint` in TypeScript while JSON delivers a `number`, so `u64` must map to `number` (token counts stay far below 2^53). Handled once for every type with `TS_RS_LARGE_INT = "number"` in `.cargo/config.toml` (verified, phase 1 step 2).
- **Promoted to:** `CONSTRAINTS.md`, `docs/concepts/architecture.md`.

### Which SQLite library?

- **Decision:** `rusqlite` with the `bundled` feature, migrations with `rusqlite_migration`. One writer thread owns the write connection and commits batched inserts (about every 16 ms); readers use separate connections; the database runs in WAL mode.
- **Date:** 2026-11-07
- **Rationale:** the event log is append-heavy with few distinct queries, so `sqlx`'s compile-time checked queries add little, while its async runtime coupling, offline query cache in CI and heavier build cost every change. A bundled SQLite is the same version on Linux, macOS and Windows. Versions at decision time: `rusqlite` 0.41.1, `rusqlite_migration` 2.6.0.
- **Promoted to:** `CONSTRAINTS.md`, `docs/concepts/architecture.md`.

### Direction after the validation

- **Decision:** proceed, focused on observable orchestration (the event log as the product).
- **Date:** 2026-11-07
- **Rationale:** the market is crowded and first-party tools keep absorbing parallel sessions, but no tool combines a live dependency graph, a Gantt and replay over one cross-provider log. The project's main goal (learning plus personal use) holds either way.
- **Promoted to:** `PRD.md` (Positioning).

### Repository structure

- **Decision:** Cargo workspace with a Tauri-free core crate (`crates/orquestra-core`), a headless CLI (`crates/orquestra-cli`), a thin Tauri shell (`src-tauri/`) and the React app in `src/`.
- **Date:** 2026-11-07
- **Rationale:** the core builds and tests without WebKit, and the CLI gives end-to-end tests without a GUI.
- **Promoted to:** `CONSTRAINTS.md`.

### Documentation language

- **Decision:** English.
- **Date:** 2026-11-07
- **Rationale:** easier outside contributions if the project is opened up.
- **Promoted to:** `CLAUDE.md`.

### How the brief reaches a worker

- **Decision:** on stdin, not as a command-line argument.
- **Date:** 2026-11-07
- **Rationale:** verified with Claude Code 2.1.319; avoids the Windows command-line length limit and shell quoting.
- **Promoted to:** `docs/concepts/agent-cli-contracts.md`.
