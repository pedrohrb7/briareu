<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="src/assets/brand/briareu-assinatura-negativo.svg">
    <img alt="Briareu" src="src/assets/brand/briareu-assinatura.svg" height="48">
  </picture>
</h1>

Local-first desktop app for observable multi-agent coding: a leader agent splits a task, worker agents (Claude Code, Codex, other CLIs) run the parts in parallel in isolated git worktrees, and the UI shows who is doing what, what it costs and what changed, live and replayable from one event log.

**Status:** pre-alpha. Phase 1 is built: you write the subtasks of a goal by hand, Briareu runs each one as a Claude Code worker in its own git worktree (up to 8 at once), and the desktop app shows every worker live on a board, with its events, raw output, tokens, cost, denied commands and changed files. Phase 2a is built too: a Claude Code leader reads the repository, proposes subtasks with dependencies for you to review, edit and approve, coordinates the workers, answers their questions or passes them to you, runs the checks and delivers a summary; you approve it and apply the result to your folder, from the desktop app (with a live delegation graph) or headless with `briareu lead` and `resume`. Applying puts the finished work in your folder as uncommitted changes, after a preview with the code changes and with a one-step undo; Briareu never commits or merges on your branch, except the first commit of a folder that has none, and only when you ask for it. Try it with `examples/leader-feature/`. Plans: `docs/features/phase-1-workers/plan.md`, `docs/features/phase-2a-leader/plan.md`; product context: `PRD.md`.

## Stack

Tauri 2 desktop shell, Rust core (`crates/briareu-core`, no Tauri dependency), React 19 + TypeScript + Vite frontend.

## Prerequisites

- Rust stable (`rustup`; `rust-toolchain.toml` selects the channel and components).
- Node 24 (`.nvmrc`) and npm.
- [Claude Code](https://code.claude.com) on `PATH`, logged in (run `claude` once). Briareu never stores credentials.
- Tauri system libraries, only for the desktop app (the core and CLI build without them):
  - Void Linux:
    ```
    sudo xbps-install -S base-devel pkg-config libwebkit2gtk41-devel gtk+3-devel libsoup3-devel librsvg-devel openssl-devel libayatana-appindicator-devel
    ```
  - Debian / Ubuntu:
    ```
    sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
    ```
  - macOS, Windows and other distributions: [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/).

## Setup

```
npm install
```

Upgrading from a build made before the rename to Briareu (2026-11-09; the codename was Orquestra): the app now keeps its data in `dev.briareu.desktop` under the local data directory, reads only `BRIAREU_*` environment variables and creates `briareu/*` branches. Orchestrations recorded under the codename stay in the old folder and are not shown. To clean them up by hand, delete the old `dev.orquestra.desktop` folder, then in each repository run `git worktree prune` and delete the `orquestra/*` branches (`git branch --list 'orquestra/*'` lists them). An `ORQUESTRA_DATA_DIR` or `ORQUESTRA_LOG` left in a shell profile is ignored; rename it to `BRIAREU_DATA_DIR` or `BRIAREU_LOG`.

## Running

```
npm run tauri dev
```

Opens the desktop window with hot reload of the frontend. `npm run dev` serves only the frontend at `http://localhost:1420`, without the Rust side.

On Linux the window needs a graphical session (X11 or Wayland). Over SSH, connect with X11 forwarding (`ssh -Y`, with `X11Forwarding yes` in the server's `sshd_config` and an X server on your client); without a display the app exits with `no graphical display found`. A shell inside a tmux server started without a display does not get one either.

In the app: **New orchestration**, pick a git repository (it needs at least one commit; a folder that is not a repository, or has no commits yet, offers **Make the first commit...**, which shows what it would hold and asks for your name and email before it commits), write the goal and one subtask per worker (title and brief), optionally a model (for example `claude-haiku-5-5`), the concurrency and the commands workers may run (for example `npm test`), then **Start**. With a leader instead, write only the goal: the leader proposes the subtasks, and you review, edit and approve the plan before any worker starts. Click a card to open the worker panel; **Apply this result** (manual) or **Apply to my folder** (the final review of a leader orchestration) opens a dialog that lists what would change, with the code changes of each file, and **Undo last apply** takes the latest apply back. `Ctrl+,` opens Settings (theme and mode, and the default configuration for new orchestrations, see below). Quitting while workers run asks first, and stops them; so do Ctrl-C in the terminal and SIGTERM. Workers stopped this way, or by a crash, end `interrupted` and are not resumed.

### Agent configuration: Isolated or Mine

Each orchestration runs its Claude Code agents with one of two configuration sources, chosen per role (leader and workers) when you create it and kept for the whole orchestration:

- **Isolated** (the default): only the repository's own settings. Nothing from your Claude Code configuration reaches the agents.
- **Mine**: your skills, agents, commands, `CLAUDE.md`, plugins, hooks, MCP servers and settings load as in your terminal, with your permission rules added to the orchestration's allowlist. Briareu still sets the permission mode, keeps its git guard and the sandbox, and always connects its own `briareu` MCP server (yours never replaces it). Anything that would prompt is denied, as always.

Mine has a cost and some limits, and the new orchestration form lists them in a warning when you pick it:

- Your hooks and plugins run in every agent, outside the sandbox, as your user; your skills, plugins and MCP servers add to each agent's context, so a run can cost more.
- Files git does not track (an ignored `CLAUDE.local.md`, an untracked `CLAUDE.md` or skill) are not in the agents' worktrees and do not load; the form names the ones it found. In some setups `.claude/settings.local.json` does not load either.
- A subagent whose definition asks for its own worktree (`isolation: worktree`) is refused, because Claude Code would create a worktree and branch in your own checkout. The form names the user and project agents it found; plugin agents that ask for one are refused the same way.
- Background tasks are turned off for these agents (`CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1`), so subagents run in the foreground.
- A hook of yours that rewrites a git command is caught after the command runs once, and the agent is stopped.
- Your deny rules can hide Briareu's own tools. An agent that cannot see them fails at start as `briareu_tools_hidden`, in either source, and the message names the missing tools; allow `mcp__briareu` in your settings.
- A manual worker has no Briareu tools, in either source.

Settings > Agents sets the default for new orchestrations, one for the leader and one for the workers; it saves at once and only affects orchestrations created afterwards. A CLI that cannot load your configuration yet runs isolated, and the form says so. The worker panel's **Loaded** section shows what an agent loaded (skills, agents, plugins, MCP servers and their state), and the orchestration header says when it runs on your configuration.

Headless, to see how an adapter reads a recorded worker stream:

```
cargo run -p briareu-cli -- replay --provider claude-code crates/briareu-core/tests/fixtures/claude_code/write_edit.jsonl
```

## Headless CLI

`briareu` runs orchestrations without the desktop app, on the same core and the same data directory, so a headless run shows up in the app.

```
cargo run -p briareu-cli -- run orchestration.json [--yes] [--allow-git-remotes] [--json] [--data-dir D] [--claude-program P]
cargo run -p briareu-cli -- lead leader.json [--yes] [--allow-git-remotes] [--json] [--data-dir D] [--claude-program P]
cargo run -p briareu-cli -- resume <orchestration id or short id> [--json] [--data-dir D] [--claude-program P]
cargo run -p briareu-cli -- apply <orchestration id or short id> [--worker W] [--yes] [--conflict-markers] [--json] [--data-dir D]
cargo run -p briareu-cli -- undo <orchestration id or short id> [--yes] [--json] [--data-dir D]
cargo run -p briareu-cli -- first-commit <folder> [--all] [--yes] [--name N] [--email E] [--files-checked] [--json] [--data-dir D]
cargo run -p briareu-cli -- list [--json] [--data-dir D]
cargo run -p briareu-cli -- show <orchestration id or 8-character short id> [--diff WHAT [--file PATH] [--whole]] [--json] [--data-dir D]
cargo run -p briareu-cli -- log <worker id> [--raw] [--json] [--data-dir D]
cargo run -p briareu-cli -- replay --provider claude-code <file>
```

- `run` creates the orchestration, prints one line per worker state change and per change of a worker's last step (prefixed with the task slug), then a summary with state, tokens, cost (`est.` while not final), changed files and denials per worker, the total and the worktree root. `--yes` starts on a repository with uncommitted changes (a nested repository that `first-commit` left out counts as one: it stays untracked). `--allow-git-remotes` lets the agents use git remotes (see below). `--workers-config isolated|mine` (`run` and `lead`) and `--leader-config isolated|mine` (`lead`) choose the configuration source (see "Agent configuration" above) and replace the file's `workers_config` and `leader_config`; a source left out everywhere is Isolated. On a folder that is not a repository, or has no commits, `run` and `lead` exit 2 and name the command that makes the first commit. `--json` prints one stream message per line on stdout and nothing else (errors go to stderr). Ctrl-C or SIGTERM stops the workers (they end `interrupted`) and exits 130.
- `lead` creates a leader orchestration and follows it at a prompt: the leader proposes a plan, and you `approve` or `reject <feedback>` it, `answer <q-ref> <text>` its questions, `tell <text>` it anything, then `approve-result` or ask for `changes <feedback>`, and put the work in your folder with `apply` (it prints the preview), `diff <n|path> [whole]` (the code changes of one file of that preview), `apply yes` and `apply markers`, and take it back with `undo` (`help` lists every command). `merge` no longer exists: it answers that Briareu does not merge into your branch. `quit` leaves the run going; `resume` opens it again, and its `restart` command starts a stopped or interrupted leader. With `--json`, stdout carries one stream message per line and each stdin line is an `ApiRequest`. Ctrl-C stops the leader and the workers (they end `interrupted`) and exits 130.
- `apply` puts an orchestration's finished work in your folder as uncommitted changes, for a manual or a leader orchestration, running or completed. Without `--yes` it prints the preview and writes nothing: the files it would write, the ones it would combine with your edits, the ones already in your folder, and the conflicts (a file you both changed in the same lines, with the agents' version). With `--yes` it applies, printing the preview first. A conflict is never written by accident: with `--yes` alone and conflicts left, nothing is written and the exit code is 2; `--yes --conflict-markers` writes conflict markers where you both changed the same lines and keeps your version of the other conflicts. `--conflict-markers` without `--yes` only previews and says nothing was written. If your folder or the work changed since the preview, `--yes` writes nothing, prints the new preview and exits 2. `--worker` (manual orchestrations only) names the result to apply: a task slug, a worker id or the task's 1-based position; without it a manual orchestration lists what waits. `--json` prints the `ApplyPreview`, or with `--yes` the `ApplyOutcome`. In the `lead` loop the same steps are `apply`, `apply yes` and `apply markers` (markers are written only by `apply markers`, after an `apply` that listed conflicts; any other line drops the preview), and an expired preview asks you to type `apply` again.
- `undo` takes the latest apply back. Without `--yes` it prints what it would revert; with it, it reverts. Files you changed after the apply are left as they are and listed. Only the latest apply can be undone.
- `first-commit <folder>` makes the first commit of a folder that is not a git repository (it runs `git init` first) or has no commits: the only commit Briareu makes on your branch. Without `--yes` it prints what the commit would hold and writes nothing: branch, message (`Initial commit`), the name and email, the number and size of the files, nested repositories that are left out, the files to check first (likely secrets, build output, very large files) and the top level of the tree (`--all` lists every file). With `--yes` it prints that preview and makes exactly that commit; if the folder changed meanwhile it writes nothing, prints the new preview and exits 2. The name and email default to your git configuration and `--name` and `--email` replace them for this commit only (nothing is written to any git config); with `--yes` both are required, and when files are listed under "Check these first" you must check them and add `--files-checked` (never implied). Your hooks and signing run as for any commit. It refuses your home folder (and the folders above it), the filesystem root, a drive root, a mount point, a bare repository, a folder inside another repository that has no commits, and a repository that already has a commit. `--json` prints one object with the preview (and the file list with `--all`, and the outcome with `--yes`).
- `list` prints one line per orchestration, newest first. `show` prints the base commit (with "your first commit, made with Briareu" when Briareu made it, and a line "First commit 1a2b3c4 made at your request on main at HH:MM UTC: N files"), permissions, whether git remotes are allowed, every worker with branch, worktree path, tokens, cost, changed files (a rename prints "renamed old -> new") and denials, the `Config:` line ("Leader: your configuration · Workers: isolated"), for each agent a `loaded:` block (what its configuration loaded; "nothing from your configuration" for Isolated, "not reported" for a Mine agent that has not reported), the subagents Briareu refused, what was applied (number, time, branch, subtasks, file counts, state, and what was not applied), the open notices, and the totals.
- `show <id> --diff WHAT` prints the code changes of one result instead: `WHAT` is `branch` (the orchestration branch of the latest review summary), a subtask ref such as `s2` (a leader orchestration's accepted attempt), a task slug, a worker id or a 1-based task position. Every changed file is printed unless `--file PATH` names one; `--whole` prints the whole file instead of the changes with their context (up to 20,000 lines). The format is one column with no color: line numbers, then ` ` for context, `+` added and `-` removed, hunk headers like `@@ 40-52 -> 40-61 @@`; binary, symlink, submodule, line-ending-only and too-large files get a one-line description that names where to open them. `--json` prints one object per file, one per line. `log` prints every entry of a worker in full, including `config_loaded` for a Mine agent (an Isolated agent's is omitted; `--json` keeps it) and tags the events of a subagent `[subagent <name>]`; `--raw` prints the agent's raw stdout lines.
- `list`, `show` and `log` open the data directory like the app does: a worker left running by a crashed process is marked `interrupted` and its leftover process is stopped.

The orchestration file is the API's `NewOrchestration` as JSON; only `goal`, `repo_path` and `tasks` are required:

```json
{
  "goal": "Add a greeting",
  "repo_path": "/path/to/a/git/repository",
  "concurrency": 2,
  "model": "haiku",
  "allowed_commands": ["node -e"],
  "tasks": [
    { "title": "Write the file", "brief": "Create hello.txt containing hello." },
    { "title": "Check node", "brief": "Run node -e \"console.log(7)\" and report the output." }
  ]
}
```

A relative `repo_path` is resolved against the directory you run `briareu` from, not the file's folder. Optional: `concurrency` (1 to 8, default 4), `model`, `allowed_commands`, `bypass_permissions` (default false), `allow_git_remotes` (default false; what `--allow-git-remotes` sets), `confirm_dirty` (what `--yes` sets), `workers_config` (`isolated` or `mine`, default `isolated`; what `--workers-config` sets). Workers run in `<data dir>/worktrees/<short id>/<task slug>/` on the branch `briareu/<short id>/<task slug>`; the repository's own checkout is never touched.

The `lead` file is the API's `NewLeaderOrchestration`: the same fields without `tasks`, plus the `leader` (the leader writes the subtasks). `model` is the workers' model; the leader's goes in `leader.model`, and either one left out uses the CLI's default:

```json
{
  "goal": "Add a greeting",
  "repo_path": "/path/to/a/git/repository",
  "leader": { "provider": "claude_code", "model": "sonnet" },
  "model": "haiku",
  "allowed_commands": ["npm test"]
}
```

The `lead` file takes `allow_git_remotes` and `leader_config` too (`isolated` or `mine`, default `isolated`; what `--leader-config` sets). A leader orchestration also has an orchestration branch, `briareu/<goal slug>-<short id>`, checked out in `<data dir>/worktrees/<short id>/_orchestration/`: workers start from it and the leader merges each accepted result into it.

Data directory: `--data-dir`, else `BRIAREU_DATA_DIR`, else `dev.briareu.desktop` under the local data directory (`~/.local/share` on Linux, `~/Library/Application Support` on macOS, `%LOCALAPPDATA%` on Windows), the folder the desktop app uses. Only one Briareu process can use a data directory at a time, so `apply`, `undo` and `first-commit` fail with exit 3 while the desktop app is running on the same one.

Exit codes:

| Code | Meaning |
| --- | --- |
| 0 | Success: every worker succeeded, or a leader orchestration ended well (`list`, `show`, `log`: printed). Also when the reader of stdout closes the pipe for `list`, `show`, `log` or `replay` (`briareu list \| head -1`): nothing more is printed, like other Unix tools |
| 1 | `run`: at least one worker did not succeed (failed, cancelled or interrupted). `lead`, `resume`: the orchestration was cancelled. `replay`: a line did not parse |
| 2 | Invalid input: unreadable or invalid file, rejected fields, repository not found or not a git repository, no commits, uncommitted changes without `--yes`, unknown id. `apply` and `undo`: the apply is blocked (an operation such as a rebase is in progress, nothing to apply, not the latest apply, ...), conflicts were left unapplied, the preview is stale (`changed`) or expired (`preview_expired`). `first-commit`: refused (`first_commit_blocked`), the folder changed since the preview, it already has a commit, the preview was cancelled, the name, email or `--files-checked` is missing. `run` and `lead` on a folder that needs its first commit |
| 3 | The data directory is in use by another Briareu process (the desktop app or another `briareu`) |
| 4 | The data directory cannot be opened, or an internal error. `apply`: the write failed and was rolled back (`apply_failed`: your folder is as it was), or a git command timed out. `first-commit`: the commit failed (`first_commit_failed`: no commit was made; git's or the hook's output is printed) |
| 130 | `run`, `lead` or `resume` was interrupted by Ctrl-C or SIGTERM, or stdout was closed while work could still run: the leader and running workers are stopped and marked interrupted, as with Ctrl-C, and `lead` and `resume` print the `briareu resume <id>` hint on stderr. If the work, including a leader orchestration's clean-up, had already ended, they finish with their normal code |

## Applying results to your folder

Briareu does not merge into your branch. Finished work reaches your folder only when you apply it, from the desktop app (**Apply this result** on a manual worker, **Apply to my folder** in a leader orchestration's final review and on its completed page) or with `briareu apply`.

- The preview comes first and writes nothing. It lists the files that would be written, the ones combined with your own uncommitted edits (git merges them when you did not touch the same lines), the ones already in your folder, and the conflicts. Every file has its code changes.
- An apply writes working-tree files only. It never commits, stashes, switches branches or changes your index, and it refuses to run while a merge, rebase, cherry-pick or revert is in progress in your folder.
- Conflicts (you and the agents changed the same lines, or the same file in incompatible ways) are never written by accident. You can apply the rest and keep your version, or write conflict markers where both of you changed the same lines, after a separate confirmation that shows what gets markers and what keeps your version. Markers are written only by that explicit choice (`apply markers`, or `--yes --conflict-markers` in the CLI).
- **Undo** puts back what the latest apply wrote. A file you changed after the apply is left as it is and listed. A copy of what was replaced is kept under `<data dir>/applies/` for the latest apply only.
- If the app or the CLI stops in the middle of an apply, the next start rolls it back (or finishes an undo).
- **Git remotes.** Agents may not run git commands that reach a remote (`push`, `pull`, `fetch`, `clone`, `remote`, `ls-remote`, `submodule`), other repositories or other branches. A blocked command is denied and shown in the activity. **Allow git remotes** (`--allow-git-remotes`, `allow_git_remotes` in the file) lifts only the remote commands, for that orchestration, and every remote command that ran is listed in Needs you. If something changed in your repository while a worker ran (a branch that moved, a new ref, your HEAD), a notice says what, and stays until you dismiss it.
- **Skip prompts** (`bypass_permissions`) runs the worker in the operating system's sandbox, which Briareu requires: on Linux install `bubblewrap` and `socat`, otherwise creating the orchestration is refused and says what is missing; it is not available on Windows yet. Claude Code still refuses a repository's own `ask` rules in that mode (this is not a complete list of what it refuses). The sandbox does not protect all of `.git`: Briareu blocks the git commands that move other branches and checks your repository's refs after each worker, but a shell redirect into `.git` is not caught until that check reports it.
- Claude Code 2.1.314 or newer is required for workers (older ones end `cli_too_old`).

## Worktrees and cleanup

Every worker runs in `<data dir>/worktrees/<short id>/<task slug>/` on its own branch `briareu/<short id>/<task slug>`, created from the orchestration's base commit (in a leader orchestration, from the orchestration branch). Workers never touch your checked-out branch, index or working tree; only an apply that you confirm writes in your folder, and only as uncommitted changes. A manual orchestration never deletes worktrees or branches, whatever the worker's state, so you can inspect, diff and merge the work yourself (the worker panel and `briareu show` print both), or apply it to your folder (below). A leader orchestration cleans up when you approve its final result: every worker worktree and branch and the orchestration worktree are removed, and the orchestration branch stays (apply the result to your folder, or merge that branch yourself). To remove them by hand:

```
git -C /path/to/repo worktree remove <data dir>/worktrees/<short id>/<task slug>   # one worktree
git -C /path/to/repo branch -D briareu/<short id>/<task slug>                      # its branch
git -C /path/to/repo worktree prune                                                # after deleting worktree folders by hand
```

## Known limitations

- Claude Code is the only agent CLI, as worker and as leader (Codex and the Gemini CLI come in phase 2b).
- Applying never commits, and only the latest apply can be undone. The first commit of a folder is the only commit Briareu makes; Windows volume mount points are not recognized as protected folders (drive and share roots are), and a clean filter other than git-lfs runs as it would for your own `git add` while the first commit previews the folder.
- A nested git repository inside a folder is left out of its first commit and stays untracked; `briareu run` then needs `--yes`, because the working tree is not clean.
- Commands a worker needs beyond file edits must be in the orchestration's allowlist; anything else is denied and listed (live approval from the UI is not planned yet). Bypassing permissions is an explicit, flagged opt-in.
- A stopped or interrupted worker is not resumed; start a new orchestration to rerun it (a leader can run its subtask again).
- Worktrees and branches of a manual orchestration are kept until you remove them (above).
- Submodules are not initialized in worktrees. The repository's `post-checkout` hook runs during `git worktree add`, as it would for you.
- Live tokens and cost are estimates (marked `est.`) until the worker ends; the final numbers come from Claude Code. A model missing from the price table shows no live cost.
- One process per data directory: the app and a headless `briareu run` need different data directories to run at the same time.
- If the app is killed outright (SIGKILL, power loss), its workers keep running until they finish or until the next start, which stops leftover processes on Linux and marks the workers `interrupted`. Other platforms are not built or tested yet.
- English only; Portuguese, Spanish and French come later (PRD O25).

## Testing

```
cargo test --locked                          # core, CLI and fake agent
cargo clippy -p briareu-core -p briareu-cli -p briareu-fake-agent --all-targets --locked -- -D warnings
cargo fmt --all --check
npm run lint && npm run typecheck && npm test
cargo test -p briareu-core export_bindings  # regenerate src/bindings/ after changing a bridge type
```

The desktop shell needs the system libraries and a built frontend: `npm run build && cargo clippy -p briareu-desktop --all-targets -- -D warnings`.

## Building

```
npm run tauri build
```

Produces installers for the current platform under `target/release/bundle/`. See `DEPLOY.md`.

## Layout

```
crates/briareu-core/     canonical events, adapters (Claude Code), store, git, runner, orchestrator and leader conductor, MCP server and git guard hooks, apply and diff engines, first commit, API
crates/briareu-cli/      `briareu` binary: headless runs, lead/resume, apply/undo, first-commit, list/show/log, replay of recorded streams
crates/briareu-fake-agent/  test-only stand-in for an agent CLI (replays recorded streams, plays scripted MCP sessions)
src-tauri/               Tauri shell: window, commands, event bridge, notifications
src/                     React app: orchestrations list, new orchestration form, board, activity, plan review, worker panel, apply dialog and code diffs, first commit dialog, settings
examples/                one example task per orchestration pattern (leader-feature)
docs/                    concepts, features (plan, spec, log), backlog, quality
```

Conventions for contributors and agents: `CLAUDE.md`.

## Environment variables

`BRIAREU_DATA_DIR` (optional) selects the data directory of the CLI and of the desktop app. `BRIAREU_TMP_ROOT` (optional, an absolute path; empty means unset; a relative value is refused, and the desktop app shows a startup error) is where each worker gets its temporary directory (`TMPDIR`), in `<root>/<orchestration short id>/<worker short id>`; the default is `~/.config/briareu/tmp` (the sandbox limits the path to 75 bytes on Linux, so keep the root short), and the CLI and the desktop app both honor it. `CLAUDE_CONFIG_DIR` (optional, an absolute path; a relative value is refused by the CLI and by the desktop app at startup) is your Claude Code folder, the one Claude Code itself reads: Briareu looks for your subagent definitions there when an orchestration runs on Mine; the default is `~/.claude`. `BRIAREU_LOG` (optional) is a `RUST_LOG`-style log filter for both; the desktop app writes `<data dir>/logs/briareu.<date>.log` (daily rotation, 7 files kept). `TAURI_DEV_HOST` is read by `vite.config.ts` only when developing against a device on the network.
