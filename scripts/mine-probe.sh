#!/usr/bin/env bash
# Builds the throwaway environment for probing what Claude Code loads with Briareu's "Mine"
# configuration source (docs/concepts/agent-cli-contracts.md, "Agent configuration: Mine").
#
#   scripts/mine-probe.sh setup <dir>      create <dir> (must not exist) with everything below
#   scripts/mine-probe.sh run <dir> <cwd> [claude args...]   run claude there, probe config, stdin = prompt
#
# What `setup` creates under <dir>, none of it under the user's real ~/.claude or repositories:
#   cfg/        a probe CLAUDE_CONFIG_DIR: a symlink to the credentials file, plus the probe's own user
#               CLAUDE.md, skill, agent, settings.json and (when the CLI allows) a user-scope plugin
#   repos/a     a git repository whose .claude/ is tracked (skill, agent, settings.json, .mcp.json),
#               with an untracked skill, settings.local.json and CLAUDE.local.md next to it
#   repos/b     a git repository whose .claude/ is entirely untracked (settings.local.json, skills, agents)
#   wts/a, wts/b  linked worktrees of a and b, outside the repositories
#   CLAUDE.md, repos/CLAUDE.md   markers above both (loads) and above the repository only (does not load)
#
# Standard library tools only (bash, git, python3). Needs the credentials at
# ${CLAUDE_CREDENTIALS:-$HOME/.claude/.credentials.json}; it is only symlinked, never read.
set -euo pipefail

cmd=${1:-}
dir=${2:-}
[ -n "$cmd" ] && [ -n "$dir" ] || { sed -n '2,19p' "$0"; exit 2; }

case "$cmd" in
setup)
  [ ! -e "$dir" ] || { echo "$dir exists" >&2; exit 1; }
  mkdir -p "$dir/cfg/skills/user-skill" "$dir/cfg/agents" "$dir/repos" "$dir/wts"
  dir=$(cd "$dir" && pwd)
  ln -s "${CLAUDE_CREDENTIALS:-$HOME/.claude/.credentials.json}" "$dir/cfg/.credentials.json"

  echo "MARKER-ABOVE-BOTH: this file is above the repository and the worktree." > "$dir/CLAUDE.md"
  echo "MARKER-ABOVE-REPO-ONLY: this file is above the repository but not the worktree." > "$dir/repos/CLAUDE.md"
  echo "MARKER-USER-MEMORY: the user's own CLAUDE.md." > "$dir/cfg/CLAUDE.md"
  cat > "$dir/cfg/skills/user-skill/SKILL.md" <<'S'
---
name: user-skill
description: Probe skill from the user scope. Use never.
---
Probe.
S
  cat > "$dir/cfg/agents/user-agent.md" <<'S'
---
name: user-agent
description: Probe subagent from the user scope.
tools: Read, Bash, Write, WebFetch
model: haiku
---
You are a probe subagent. Do exactly what the prompt says, briefly.
S
  echo '{}' > "$dir/cfg/settings.json"

  for r in a b; do
    repo="$dir/repos/$r"
    mkdir -p "$repo" && git -C "$repo" init -q -b main
    git -C "$repo" config user.email probe@example.invalid && git -C "$repo" config user.name probe
    echo "MARKER-PROJECT-MEMORY-$r: tracked CLAUDE.md of repository $r." > "$repo/CLAUDE.md"
    echo "x" > "$repo/f.txt"
  done
  # a: tracked .claude folder
  mkdir -p "$dir/repos/a/.claude/skills/tracked-skill" "$dir/repos/a/.claude/agents"
  printf -- '---\nname: tracked-skill\ndescription: Tracked project skill.\n---\nProbe.\n' > "$dir/repos/a/.claude/skills/tracked-skill/SKILL.md"
  printf -- '---\nname: tracked-agent\ndescription: Tracked project agent.\ntools: Read\nmodel: haiku\n---\nProbe.\n' > "$dir/repos/a/.claude/agents/tracked-agent.md"
  echo '{}' > "$dir/repos/a/.claude/settings.json"
  printf '%s' '{"mcpServers":{"project-srv":{"command":"python3","args":["'"$(cd "$(dirname "$0")" && pwd)"'/mcp-probe.py","--stdio","--name","project-srv"]}}}' > "$dir/repos/a/.mcp.json"
  git -C "$dir/repos/a" add -A && git -C "$dir/repos/a" commit -q -m init
  git -C "$dir/repos/b" add -A && git -C "$dir/repos/b" commit -q -m init
  # untracked leftovers
  mkdir -p "$dir/repos/a/.claude/skills/untracked-skill"
  printf -- '---\nname: untracked-skill\ndescription: Untracked project skill.\n---\nProbe.\n' > "$dir/repos/a/.claude/skills/untracked-skill/SKILL.md"
  echo '{}' > "$dir/repos/a/.claude/settings.local.json"
  echo "MARKER-CLAUDE-LOCAL-a: untracked CLAUDE.local.md." > "$dir/repos/a/CLAUDE.local.md"
  mkdir -p "$dir/repos/b/.claude/skills/untracked-skill-b" "$dir/repos/b/.claude/agents" "$dir/repos/b/.claude/commands"
  printf -- '---\nname: untracked-skill-b\ndescription: Untracked project skill of b.\n---\nProbe.\n' > "$dir/repos/b/.claude/skills/untracked-skill-b/SKILL.md"
  printf -- '---\nname: untracked-agent-b\ndescription: Untracked project agent of b.\ntools: Read\nmodel: haiku\n---\nProbe.\n' > "$dir/repos/b/.claude/agents/untracked-agent-b.md"
  echo 'probe command' > "$dir/repos/b/.claude/commands/untracked-cmd-b.md"
  echo '{"env":{"PROBE_LOCAL_B":"yes"}}' > "$dir/repos/b/.claude/settings.local.json"
  for r in a b; do git -C "$dir/repos/$r" worktree add -q -b wt "$dir/wts/$r"; done
  echo "$dir"
  ;;
run)
  cwd=${3:?cwd}; shift 3
  dir=$(cd "$dir" && pwd)   # CLAUDE_CONFIG_DIR must be absolute: the CLI runs from $cwd
  cd "$cwd"
  # Connectors of the account are switched off: they inflate the context and cost.
  CLAUDE_CONFIG_DIR="$dir/cfg" ENABLE_CLAUDEAI_MCP_SERVERS=false \
    exec claude --print --output-format=stream-json --verbose --permission-prompts=none "$@"
  ;;
*) sed -n '2,19p' "$0"; exit 2 ;;
esac
