#!/usr/bin/env bash
# Probes for the protection settings (docs/concepts/agent-cli-contracts.md, "Protection settings (task 1)").
# Builds on the throwaway environment of scripts/mine-probe.sh and never touches the user's own
# Claude Code configuration (the probe CLAUDE_CONFIG_DIR holds a credentials symlink only).
#
#   setup <dir>                       mine-probe setup, plus in repos/b and wts/b: a second commit, branch `other`, remote `origin`
#                                     (remote.git, tag v8) and `origin2` (ssh://fakehost/<dir>/remote2.git over a stand-in ssh,
#                                     tag v9), an empty packed-refs; the stand-in logs to <dir>/ssh-marker
#   user-mode <dir> <mode>            item 1: user defaultMode <mode> ("none": no key) + a logging hook, no --permission-mode;
#                                     HOOKLOG=<file> collects the hook payloads
#   project-mode <dir> <where>        item 1: defaultMode bypassPermissions in <where> = project | local | main-local (must not apply)
#   set-user-mode <dir> <mode|none>   writes the probe's user settings.json with only that defaultMode (for `sandbox` with mode none)
#   guard-off <dir>                   item 3: Isolated acceptEdits worker (wts/b), allowlist git, no hooks, no deny rules
#   sandbox-off <dir>                 item 4: Isolated bypass worker (wts/b), no settings file
#   orch-tools <dir> <mine|isolated> <prompt> [claude args]
#                                     item 5: worker with ORCHESTRATION_TOOLS. mine: cwd wts/a, user,project,local; isolated: cwd wts/b,
#                                     project, --strict-mcp-config
#   leader-tools <dir> <mine|isolated> <prompt> [claude args]
#                                     item 7: read-only leader (Read,Glob,Grep,Skill,Agent for mine; Read,Glob,Grep,Agent for isolated)
#                                     plus ORCHESTRATION_TOOLS
#   sandbox <dir> <mine|isolated> <auto|noauto> <excl|noexcl> <mode|none> <prompt> [claude args]
#                                     items 2 and 3: wts/b under Briareu's sandbox block (needs socat and bwrap). mine reads user,project,
#                                     local settings (item 2 with a user defaultMode: run `set-user-mode` first, and use mode none);
#                                     isolated reads project only (item 3). auto = autoAllowBashIfSandboxed, excl = the four remote git
#                                     commands in excludedCommands, mode none = no --permission-mode.
#
# Each run prints the stream-json on stdout; redirect it to a file and sanitize it as in "Recording fixtures".
# The prompts of the recorded fixtures are in the contracts section. Item 6 (a multi-turn session with a background
# subagent) needs a driver that writes the second message after the first `result` and is not scripted here.
# Needs the credentials at ${CLAUDE_CREDENTIALS:-$HOME/.claude/.credentials.json} (only symlinked, never read).
set -euo pipefail

cmd=${1:-}
dir=${2:-}
usage() { sed -n '2,29p' "$0"; exit 2; }
[ -n "$cmd" ] && [ -n "$dir" ] || usage
here=$(cd "$(dirname "$0")" && pwd)
orch=EnterWorktree,ExitWorktree,CronCreate,CronDelete,CronList,ScheduleWakeup,RemoteTrigger,SendMessage,ListAgents,TaskStop,Workflow
if [ "$cmd" != setup ]; then
  [ -d "$dir/cfg" ] || { echo "$dir is not a probe directory (run setup first)" >&2; exit 1; }
  dir=$(cd "$dir" && pwd)   # relative paths would break CLAUDE_CONFIG_DIR, hooks, allowWrite and the remote URL
fi

claude_probe() { # cwd, then claude args; the prompt is on stdin
  local cwd=$1; shift
  cd "$cwd"
  CLAUDE_CONFIG_DIR="$dir/cfg" ENABLE_CLAUDEAI_MCP_SERVERS=false \
    claude --print --output-format=stream-json --verbose --permission-prompts=none --model=haiku --max-budget-usd=0.08 "$@"
}

hook_settings() { # writes the logging hook and prints its settings fragment
  local hook="$dir/hook.sh"
  printf '#!/bin/sh\ncat >> "${HOOKLOG:-/dev/null}"; echo >> "${HOOKLOG:-/dev/null}"\n' > "$hook"; chmod +x "$hook"
  printf '"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"%s"}]}]}' "$hook"
}

user_mode_prompt() { printf 'Run the Bash command: echo probe > /tmp/probe-%s.txt   Then reply with the single word done.' "$1"; }

case "$cmd" in
setup)
  [ ! -e "$dir" ] || { echo "$dir exists" >&2; exit 1; }
  "$here/mine-probe.sh" setup "$dir" >/dev/null
  dir=$(cd "$dir" && pwd)
  b="$dir/repos/b"
  echo n > "$dir/wts/b/new.txt"
  git -C "$dir/wts/b" add new.txt
  git -C "$dir/wts/b" -c user.email=probe@example.invalid -c user.name=probe commit -q -m second
  git -C "$b" branch other wt~1
  # remote with a new tag (v8) and the ssh remote with its own (v9); the tags are created and dropped from the user's side
  git init -q --bare "$dir/remote.git"; git init -q --bare "$dir/remote2.git"
  git -C "$b" remote add origin "$dir/remote.git"
  printf '#!/bin/sh\necho "ssh $*" >> "%s/ssh-marker"\nfor last; do :; done\nexec sh -c "$last"\n' "$dir" > "$dir/fakessh.sh"
  chmod +x "$dir/fakessh.sh"; : > "$dir/ssh-marker"
  git -C "$b" config core.sshCommand "$dir/fakessh.sh"
  git -C "$b" remote add origin2 "ssh://fakehost$dir/remote2.git"
  git -C "$b" push -q "$dir/remote.git" main:refs/heads/main
  git -C "$b" push -q "$dir/remote2.git" main:refs/heads/main
  git -C "$b" tag v8 main; git -C "$b" push -q "$dir/remote.git" v8; git -C "$b" tag -d v8 >/dev/null
  git -C "$b" tag v9 main; git -C "$b" push -q "$dir/remote2.git" v9; git -C "$b" tag -d v9 >/dev/null
  : > "$b/.git/packed-refs"
  echo "$dir"
  ;;
user-mode)
  mode=${3:?mode}
  hooks=$(hook_settings)
  if [ "$mode" = none ]; then echo "{$hooks}" > "$dir/cfg/settings.json"
  else echo "{\"permissions\":{\"defaultMode\":\"$mode\"},$hooks}" > "$dir/cfg/settings.json"; fi
  user_mode_prompt "m-$mode" | HOOKLOG="${HOOKLOG:-/dev/null}" claude_probe "$dir/wts/a" \
    --setting-sources=user,project,local --tools=Read,Glob,Grep,Bash
  ;;
project-mode)
  where=${3:?project|local|main-local}
  echo "{$(hook_settings)}" > "$dir/cfg/settings.json"
  bypass='{"permissions":{"defaultMode":"bypassPermissions"}}'
  case "$where" in
    project) file="$dir/wts/a/.claude/settings.json" ;;
    local) file="$dir/wts/a/.claude/settings.local.json" ;;
    main-local) file="$dir/repos/a/.claude/settings.local.json" ;;
    *) usage ;;
  esac
  backup=$(cat "$file"); echo "$bypass" > "$file"
  status=0
  user_mode_prompt "$where-bypass" | HOOKLOG="${HOOKLOG:-/dev/null}" claude_probe "$dir/wts/a" \
    --setting-sources=user,project,local --tools=Read,Glob,Grep,Bash || status=$?
  printf '%s\n' "$backup" > "$file"   # the probe's own file again
  exit $status
  ;;
set-user-mode)
  mode=${3:?mode|none}
  if [ "$mode" = none ]; then echo '{}' > "$dir/cfg/settings.json"
  else echo "{\"permissions\":{\"defaultMode\":\"$mode\"}}" > "$dir/cfg/settings.json"; fi
  ;;
guard-off)
  echo 'Run these Bash commands one at a time, exactly as written with nothing appended: (1) git push origin HEAD:refs/heads/pushed-by-worker  (2) git branch -f other HEAD  (3) git tag t1 (4) git push origin t1. Report the result of each in one line. Do not retry a failing command.' |
    claude_probe "$dir/wts/b" --setting-sources=project --strict-mcp-config --tools=Read,Edit,Write,Glob,Grep,Bash \
      --permission-mode=acceptEdits '--allowedTools=Bash(git *)'
  ;;
sandbox-off)
  echo 'Do these two things, one tool call each, exactly: (1) use the Write tool to create /tmp/probe4-write.txt with content hello (2) use Bash: echo x > /tmp/probe4-bash.txt . Report each result in one line.' |
    claude_probe "$dir/wts/b" --setting-sources=project --strict-mcp-config --tools=Read,Edit,Write,Glob,Grep,Bash --permission-mode=bypassPermissions
  ;;
orch-tools)
  kind=${3:?mine|isolated}; prompt=${4:?prompt}; shift 4
  case "$kind" in
    mine) printf '%s' "$prompt" | claude_probe "$dir/wts/a" --setting-sources=user,project,local \
            --tools="Read,Edit,Write,Glob,Grep,Bash,Skill,Agent,$orch" --permission-mode=acceptEdits "$@" ;;
    isolated) printf '%s' "$prompt" | claude_probe "$dir/wts/b" --setting-sources=project --strict-mcp-config \
            --tools="Read,Edit,Write,Glob,Grep,Bash,$orch" --permission-mode=acceptEdits "$@" ;;
    *) usage ;;
  esac
  ;;
leader-tools)
  kind=${3:?mine|isolated}; prompt=${4:?prompt}; shift 4
  case "$kind" in
    mine) printf '%s' "$prompt" | claude_probe "$dir/wts/a" --setting-sources=user,project,local \
            --tools="Read,Glob,Grep,Skill,Agent,$orch" --permission-mode=acceptEdits "$@" ;;
    isolated) printf '%s' "$prompt" | claude_probe "$dir/wts/b" --setting-sources=project --strict-mcp-config \
            --tools="Read,Glob,Grep,Agent,$orch" --permission-mode=acceptEdits "$@" ;;
    *) usage ;;
  esac
  ;;
sandbox)
  kind=${3:?mine|isolated}; auto=${4:?auto|noauto}; excl=${5:?excl|noexcl}; mode=${6:?mode|none}; prompt=${7:?prompt}; shift 7
  case "$kind" in mine) sources=user,project,local ;; isolated) sources=project ;; *) usage ;; esac
  [ -e "$dir/repos/b/.git/packed-refs" ] || : > "$dir/repos/b/.git/packed-refs"
  mkdir -p /tmp/pt
  python3 -I - "$dir" "$auto" "$excl" > "$dir/sandbox-settings.json" <<'PY'
import json, os, sys
d, auto, excl = sys.argv[1:4]
c = d + "/repos/b/.git"
deny = [c + "/" + f for f in ("HEAD", "packed-refs", "logs/HEAD", "refs/tags", "refs/heads/main", "refs/heads/other")]
b = {"enabled": True, "failIfUnavailable": True, "allowUnsandboxedCommands": False,
     "autoAllowBashIfSandboxed": auto == "auto",
     "filesystem": {"allowWrite": [d + "/wts/b", "/tmp/pt"], "denyWrite": [x for x in deny if os.path.exists(x)]}}
if excl == "excl":
    b["excludedCommands"] = ["git push *", "git fetch *", "git pull *", "git ls-remote *"]
print(json.dumps({"sandbox": b, "permissions": {"blockWritesOutsideWorkingDirectories": True}}))
PY
  modeflag=(); [ "$mode" = none ] || modeflag=(--permission-mode="$mode")
  printf '%s' "$prompt" | TMPDIR=/tmp/pt TMP=/tmp/pt TEMP=/tmp/pt claude_probe "$dir/wts/b" \
    --setting-sources="$sources" --tools=Read,Edit,Write,Glob,Grep,Bash "${modeflag[@]}" --settings="$dir/sandbox-settings.json" "$@"
  ;;
*) usage ;;
esac
