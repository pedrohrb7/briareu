# Implementation log - Protection settings

<!-- Written by /implement only, append-only. One "Run" section per /implement run and one block per task, filled from the agents' YAML reports. The stack agents read this file before coding and follow the decisions recorded here; never re-decide something already logged without a scope request. -->

## Run 2026-12-10

Spec approved by the user on 2026-12-10 ("aprove a spec e aplique as tarefas 1 e 2"); plan Approved 2026-11-16. This run covers tasks 1 and 2 only. Open questions 1 to 3 decided by the user on 2026-12-10 (spec, Decisions). `CONSTRAINTS.md` updated before the spec per the plan's precondition, plus the leader line (Decisions 1).

### Task 2 - Prototype of the Advanced section and the differences (drawn, waiting for the user's approval)

- **Files:** `docs/concepts/ui-mockups/assets/app.css` (new classes only: `.adv*`, `.card .mk`, `.ev .tag.out`, `.hnotice .clines`, warning variant of `.cfg-hints p`, `aria-checked` in `.seg`; no new token), `docs/concepts/ui-mockups/screens/{new,new-manual,running,manual,home,board,states}.html`, `docs/concepts/ui-mockups/index.html`, `docs/concepts/ui-mockups/README.md` (section "Protection settings (addendum 2026-12-10)" and two cross-references)
- **Decisions:** Advanced replaces the two old switches in every frame of the new orchestration forms, collapsed as "Briareu defaults"; each setting is a segmented radio group with every value's consequence line visible and the current one highlighted; the permission-prompts group is read-only text with a Read-only tag; the leader form notes "The leader never edits or runs commands, so this applies to the workers."; one header notice with differences, titled "This orchestration changes Briareu's protections", warning dot, one consequence line per high-impact difference; difference labels in the core's order; the board card carries a "skips prompts" mark (open lock and words).
- **Assumptions:** difference labels "Git guard off", "Git remotes allowed", "Sandbox off", "Permission mode: your settings", "Skips permission prompts", "Orchestration tools on"; stand-in texts for the two field errors, the `orchestration_branch_moved` branch and SHAs, the left-out worktree row and the Windows sandbox reason; the item 12 refused subagent (`db-expert`) is invented; `--scrolled` offsets estimated without rendering; the expanded form is tall, so Permission prompts and sometimes tools fall under the sticky footer; collapsed Advanced omits `aria-controls`.
- **Approved scope:** none
- **Migrations / env vars:** none
- **Docs pending:** none beyond the mockups README section. Not drawn (outside the task's files): the "skips prompts" mark in the inspector and the Map node (`assets/run.js`).

### Task 1 - To verify: Claude Code contracts for the protection settings (partial: items 2 and the sandbox half of 3 not run, `socat` missing)

- **Files:** `docs/concepts/agent-cli-contracts.md` (section "Protection settings (task 1)", before "## Codex"), `scripts/protection-probe.sh` (new), `crates/briareu-core/tests/fixtures/claude_code/protection_*.jsonl` (12 sanitized recordings: `user_mode_bypass`, `user_mode_auto`, `user_mode_none`, `project_bypass_ignored`, `guard_off_push`, `sandbox_off_bypass`, `enter_worktree`, `enter_worktree_mine`, `wakeup_cron`, `orchestration_misc`, `bg_leader_extra_turn`, `leader_read_only_subagent`; all replay with `briareu replay --provider claude-code`)
- **Decisions:** Claude Code 2.1.345, haiku, about 30 runs, about USD 0.12. Item 1 holds (user `defaultMode` of bypassPermissions, auto, plan, dontAsk or none is reported in `init.permissionMode` and the hook's `permission_mode`; project and local bypass have no effect; no extra flag in `-p`). Item 3, Isolated half: with the guard off, `git push`, `git branch -f`, `git update-ref`, `git tag` and a tag push run undenied; compound commands are denied by the allowlist. Item 4 holds. Item 5: `EnterWorktree` and an `isolation: worktree` subagent create the worktree in the user's main checkout (`<main>/.claude/worktrees/<name>`, branch `worktree-<name>`) and move the session's cwd there; the agent's worktree lists nothing, the main checkout gains `?? .claude/worktrees/` (design change: task 7's nested-worktree exclusion does not cover it; the repository check must report the branch; the warning must say work can land in the user's checkout). `ScheduleWakeup` keeps the `-p` process alive after `result` (second `init`, new top-level `command_lifecycle` line, second `result`), affecting tasks 4 and 6; `CronCreate` is session-only and never fires after the process ends; `SendMessage` works without a team; `RemoteTrigger` reaches the account's API (only `list` tried); `Workflow` is not offered in `-p`. Item 6: the leader keeps `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` with the tools on or off. Item 7 holds: a read-only leader with the orchestration tools cannot write files or run commands through them (subagents get the leader's tools only, also for a user agent declaring `Read, Bash, Write`); Decisions 1 fallback not needed. The 2.1.345 `init` adds `sandbox_enabled`, `served_by_anthropic`, `messaging_socket_path`, `written_at`.
- **Assumptions:** the probe account is representative; managed policy settings not probed; `Workflow` absent from `-p` is a 2.1.345 property (re-verify).
- **Approved scope:** none yet; pending the user's decision on installing `socat`.
- **Migrations / env vars:** none
- **Docs pending:** spec Design 4, task 7 and the plan edge case "CLI creates a worktree inside the agent's folder" need the `EnterWorktree` finding; rule 10's warning should name `EnterWorktree` in the user's checkout, `ScheduleWakeup`, `SendMessage` and `RemoteTrigger`; the runner's end-of-process rule needs `ScheduleWakeup`; "Last verified" line of `agent-cli-contracts.md` to 2.1.345.

### Task 1 - To verify: Claude Code contracts for the protection settings (done, second round after the user installed `socat`)

- **Files:** `docs/concepts/agent-cli-contracts.md` (section "Protection settings (task 1)" completed), `scripts/protection-probe.sh` (`sandbox` subcommand), 6 more fixtures (18 `protection_*.jsonl` in total): `protection_sandbox_user_bypass_noauto`, `protection_sandbox_acceptedits_echo`, `protection_sandbox_acceptedits_sh`, `protection_guard_off_sandbox_excluded`, `protection_guard_off_sandbox_denylist`, `protection_guard_off_fetch_refspec`
- **Decisions:** Claude Code 2.1.345, `socat` 1.8.1.3, `bwrap` 0.13.1, about USD 0.14 in total over about 40 runs. Item 2 holds: with `autoAllowBashIfSandboxed: false` every Bash of a user-bypass session runs sandboxed; in `acceptEdits` an allowlisted opaque command runs sandboxed (read-only outside the worktree) and a non-allowlisted one is denied and listed; `true` would let it run. Item 3, sandbox half: the deny-list holds for sandboxed commands (`git branch -f`, `git update-ref`, `git tag`, a fetch bringing a new tag all fail read-only), but commands in `excludedCommands` run outside the sandbox and the deny-list does not bind them: with `git fetch *` excluded, a fetch wrote a tag into the user's repository and `git fetch origin2 +refs/heads/main:refs/heads/other` force-updated a deny-listed user branch. The spec's "user's branches and tags stay read-only with the guard off and the sandbox on" holds only for sandboxed commands (design change, the user's decision). Inside the sandbox `git status` lists placeholder files (`.bashrc`, `.gitconfig`, `.gitmodules` ...) in the worktree; whether `git add -A` stages them was not tested.
- **Assumptions:** the probe's `excludedCommands` were push, fetch, pull and ls-remote; the adapter's `REMOTE_GIT_COMMANDS` may be longer.
- **Approved scope:** `socat` installed by the user (2026-12-10) for items 2 and 3.
- **Migrations / env vars:** none
- **Docs pending:** spec Design 4 deny-list sentence and the Alternatives text on `excludedCommands`; "Last verified" line of `agent-cli-contracts.md` (2.1.345).

### Task 2 - Prototype of the Advanced section and the differences (done, approved by the user 2026-12-10)

- **Files:** as in the block above.
- **Decisions:** approved by the user on 2026-12-10 with the agent's choices: segmented groups with every value's consequence line visible, the difference labels "Git guard off", "Git remotes allowed", "Sandbox off", "Permission mode: your settings", "Skips permission prompts", "Orchestration tools on", and the stand-in texts until the core's texts exist.
- **Assumptions:** none new.
- **Approved scope:** none
- **Migrations / env vars:** none
- **Docs pending:** none

### Decisions after task 1 (the user, 2026-12-10)

- `ScheduleWakeup` is never in the leader's tool list, the orchestration tools setting on or off; the workers keep it with a warning, and the runner handles a process that outlives its `result`.
- With the git guard off and the sandbox on, `excludedCommands` holds only `git push *` and `git ls-remote *`: fetch and pull over SSH fail inside the sandbox, and the user's branches and tags stay read-only to the agent's shell.
- Both go into the spec as a dated addendum (specker) before tasks 3, 4, 6 and 7.

### Review and decisions after the spec addendum (2026-12-10)

- **Review (code-reviewer, one round):** task 1 probe script fixed (the `sandbox` subcommand takes Mine or Isolated sources, `set-user-mode`, `project-mode`, absolute paths in both probe scripts, `setup` builds the tagged remotes and the ssh stand-in); task 2 mockups fixed (`aria-checked` in the base `.seg` rule, `.adv-head[disabled]`, focusable event tags with `aria-describedby`, the disabled "From your settings" reason linked to its radio, the left-out row follows the addendum, README marks the approval). Fixtures clean of personal data.
- **Approved frames the addendum overrides (the app follows the addendum, tasks 15 and 16):** event tags "in your folder", "background", "scheduled"; the orchestration-tools On consequence and the leader line; Mine warning item 12 On; the header's `orchestration_tools_on` line; the sandbox git warning under Git guard.
- **User decisions:** A1 - with the guard not on and the sandbox on, a narrow hook owned by the sandbox setting refuses the escaping forms of the exempted `git push` / `git ls-remote` (program options, local paths), no tripwire. A2 - `CronCreate`, `CronDelete`, `CronList` never in the leader's tools.
- **Pre-existing bugs registered:** `docs/backlog/bugs/2026-12-10-git-remotes-allowed-guard-and-sandbox-reach-user-repo.md` (high, fixed by tasks 4 and 6), `docs/backlog/bugs/2026-12-10-sandbox-placeholder-files-in-worktree-git-status.md` (unconfirmed, tasks 7 and 13).

### Run close (2026-12-10, paused after tasks 1 and 2)

- **Gate (full):** cargo fmt, clippy, `cargo test`, typecheck, `npm test`, `bash -n` on both probe scripts and the replay of the 18 `protection_*.jsonl` pass; `npm run lint` fails with 353 pre-existing eslint errors in `docs/concepts/ui-mockups/assets/run.js` and `vendor/` (commit 848644f, not touched here), registered in the backlog; `check:tokens` passes when run alone.
- **Docs:** `docs/concepts/agent-cli-contracts.md` (Last verified 2.1.345, the decisions, the `git branch -f` no-op, the sandbox credentials warning, the probe script); plan addendum 2026-12-10 (after the spec's task 1); spec addendum with A1 and A2 decided.
- **Next:** task 3 (tasks 3 and 5 have no open dependency; 4 and 6 are unblocked by A1 and A2).
