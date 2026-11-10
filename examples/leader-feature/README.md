# Example: a leader splits a feature

The orchestrator-workers pattern of phase 2a: a Claude Code leader reads a small Node project, proposes subtasks with dependencies, and workers implement them in their own worktrees while the leader accepts each result into the orchestration branch, runs the tests and delivers a summary for your review.

## What you need

- `briareu` built (`cargo build -p briareu-cli`), or the desktop app (`npm run tauri dev`).
- Claude Code on `PATH`, signed in (run `claude` once).
- Node and npm, for the project's `npm test`.

With `haiku` for the leader and the workers, a run costs a few cents.

## Run it

```
./seed.sh                                  # creates the project in $TMPDIR/briareu-leader-example
cargo run -p briareu-cli -- lead lead.json
```

`seed.sh` refuses a directory that exists. To seed elsewhere, pass the directory (`./seed.sh ~/tmp/math`) and change `repo_path` in `lead.json` to match. In the desktop app, choose **A leader agent** on the new orchestration form, paste the goal from `lead.json`, pick the seeded folder, set the model to `haiku` and add `npm test` and `node` to the commands.

## What to expect

1. The leader reads the repository and proposes a plan: usually a `subtract` subtask, a `divide` subtask and tests, some depending on others. Approve it with `approve`, or send it back with `reject <feedback>` (try "also add a README section") and approve the next one.
2. Workers start in dependency order, at most two at once (`concurrency`). A dependent subtask starts only after the subtask it needs is accepted into the orchestration branch.
3. `tell <text>` reaches the leader at any time (try "do not change existing tests").
4. When every subtask is accepted, the leader runs `npm test` as a check and sends a summary with its verdict. Ask for changes with `changes <feedback>` (try "add a JSDoc comment to divide") or accept with `approve-result`: the worker worktrees and branches are removed, the orchestration branch keeps the work.
5. `merge` merges the orchestration branch into `main`. With uncommitted changes in the project it is refused, with their paths, and nothing changes.

Ctrl-C stops the leader and the workers (they end interrupted); `briareu resume <short id>` opens the orchestration again, and `restart` brings the leader back to propose running the interrupted subtasks again.

To remove the project afterwards, delete its folder; the orchestration stays in Briareu's list.
