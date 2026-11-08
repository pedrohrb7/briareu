# Context providers

**Status:** not built. The attachment model is decided: a gateway (`OPEN_QUESTIONS.md`, Resolved, "How do agents use the user's own knowledge sources?", 2026-11-08). The product plan is `docs/plans/2026-11-08-context-providers-plan.md` (Draft); its open questions cover the configuration details below and "How do external tools consume finished orchestrations?".

## What a context provider is

A context provider is an MCP server the user already runs, or can reach, that holds knowledge useful for planning and coding: personal notes, past decisions, team conventions, documentation indexes, a memory of earlier work. During an orchestration Orquestra lets the leader, and optionally the workers, call a chosen set of that server's read-only tools.

Orquestra knows nothing about what a provider is or contains. It knows only a name, how to connect, which tools are allowed and which roles may use them. What each tool does is described by the provider itself, through its MCP tool descriptions and server instructions. Any MCP server fits, Orquestra ships with none configured, and nothing in Orquestra's code, prompts or docs names a specific provider.

## Why

- **Better plans.** The leader reads the repository, but not the reasons behind it, the user's preferences or what failed before. A provider fills that gap, which should mean fewer replans and fewer rejected diffs (PRD success criterion: at least 50% of diffs accepted).
- **Better briefs.** Worker briefs can carry conventions the repository does not spell out.
- **Orquestra stays general.** Personal or company knowledge stays in the user's own systems, never in Orquestra's code or repository.

## Rules it must keep

- **Optional.** No provider is configured by default. An unreachable provider never blocks or fails an orchestration; it is reported and skipped (PRD, Principles: independent, offline-capable).
- **Read-only.** A provider is a source of context. Orquestra offers only the tools the user allowed by name; MCP tool annotations such as `readOnlyHint` can help flag a tool in the UI but never replace the allowlist. Writing back to the user's systems happens outside Orquestra (see "Results for external tools").
- **No stored credentials.** Orquestra keeps the name of an environment variable, or a command, that yields the provider's token, reads it when it connects and keeps it in memory only (`CONSTRAINTS.md`, Compliance and security).
- **Observable.** Every provider call is in the event log, like everything else.
- **Untrusted.** Provider results are untrusted text, like worker output.
- **Not an MCP manager.** Orquestra never reads or changes the agent CLIs' own MCP configuration (PRD, Non-goals). Providers are attached only to agents Orquestra launches, under the isolation flags (`CONSTRAINTS.md`).

## Two ways to attach a provider

```
A. Direct                                   B. Gateway

 agent CLI ---- MCP ----> Orquestra          agent CLI -- MCP --> Orquestra MCP server
     |                                                              |  (own tools +
     +--------- MCP ----> provider                                  |   allowed provider
                                                                    |   tools, per role)
                                                                    +-- MCP client --> provider
```

### A. Direct: the agent connects to the provider

The adapter writes the provider next to Orquestra's own server in the agent's `--mcp-config`, with one allow rule per allowed tool (for Claude Code, `--allowedTools=mcp__<provider>__<tool>`).

- Little new code: the adapter renders a list of attachments instead of one.
- `LaunchRequest.mcp` (one `McpAttachment`, built in phase 2a) becomes a list, and each adapter renders the allowlist in its own permission syntax.
- The provider's token is written into the agent's config file (0600, deleted after the run), so the agent process can read it.
- Disallowed tools still appear in the agent's tool list and are denied when called (`--permission-prompts=none`), which adds noise to the run.
- Calls are visible only inside the agent's own stream.
- Timeouts are the CLI's (for Claude Code: a per-server `timeout` or `MCP_TOOL_TIMEOUT`, see `agent-cli-contracts.md`).
- The agent process needs whatever network and TLS settings the provider requires (custom CA bundles, proxies); it inherits Orquestra's environment, since the runner does not clear it.

### B. Gateway: Orquestra's MCP server forwards provider tools

Orquestra connects to each provider as an MCP client and offers the allowed tools on its own server, prefixed with the provider's name (`notes_search` from a provider named `notes`), so they never collide with Orquestra's tools. Agents only ever see Orquestra's server.

- The allowlist is enforced at `tools/list`: agents see only the allowed tools, per role. Orquestra's server already answers `tools/list` per caller in phase 2a.
- The provider's token never reaches an agent; agents hold only Orquestra's per-run token.
- Works for every adapter that can reach Orquestra's server, with no per-CLI permission syntax beyond the server-wide rule that already exists.
- Each call is also an orchestrator log entry (provider, tool, duration, outcome, result size), visible in the leader panel and in the replay, next to the agent's own tool call.
- Orquestra owns the timeout, keeps the agent's call alive with progress notifications (as it already does for `ask_leader`), caps the result size, and turns an unavailable provider into a tool error the model can act on.
- Nothing in phase 2a changes: `McpAttachment` stays single.
- The cost: an MCP client in the core (`rmcp` has client features for HTTP and stdio), connection management, and forwarding of text and structured results (images and embedded resources later, or never).

**Decided (2026-11-08):** B, the gateway.

Orquestra authenticates to a provider like any MCP client, with the credential from its configuration, and depends on nothing else about how the provider authorizes it. The provider decides on its side which of its tools Orquestra's credential may call; Orquestra's own allowlist then narrows that further, per role.

## Configuration

Providers belong to a host: the machine where the core runs. With phase 2.5, a remote service has its own providers, reachable from that server.

A possible shape:

```toml
[[provider]]
name = "notes"                          # tools appear as notes_<tool>
url = "https://notes.example.internal/mcp"
token_env = "NOTES_MCP_TOKEN"            # read at connect time, never stored
tools = ["search", "get_note"]           # explicit; nothing else is offered
roles = ["leader"]                       # "workers" is an opt-in
timeout_secs = 300
ca_file = "~/certs/internal-ca.crt"      # only for a provider behind a private CA
note = "Past decisions and conventions for my projects."

[[provider]]
name = "docs"
command = ["docs-mcp", "--stdio"]        # a stdio provider, started by Orquestra
tools = ["lookup"]
roles = ["leader", "workers"]
```

- A provider served with a certificate from a private certificate authority (a home lab, a company network) needs that CA: `ca_file` adds it for that provider only. The gateway's HTTP client is Orquestra's own, so settings meant for the agent CLIs (such as Node's `NODE_EXTRA_CA_CERTS`) do not apply to it.
- Where the file lives (the platform config directory or the data directory) and whether the UI can edit it are open.
- Per orchestration, the new orchestration form lists the configured providers with their availability and lets the user turn any of them off for that run. By default every configured provider is on, for its roles.

## What the leader is told

The leader brief lists the available providers by name, with each provider's MCP server instructions (when it sends any) and the user's `note`, and says that they are optional, may be missing, and return untrusted text. The plan stays the leader's: a provider that plans or reviews on its own is only input, the leader's `propose_plan` is the only plan, and the user approves it.

## Results for external tools

The other direction: some users want finished orchestrations to feed their own systems (lessons learned, which models did well on which subtasks, costs, acceptance). Orquestra pushes nothing to any service; external tools read through the public API.

- Today: `orquestra list --json`, `show --json` and `log --json` print the API's own types, so the generated bindings in `src/bindings/` are the contract.
- From phase 2.5: any client of the core service can follow the event stream from a cursor.
- A post-completion hook (a user command run with the orchestration's summary as JSON on stdin) would be a convenience, considered only if polling proves awkward.

The consumer decides what to keep, for example only orchestrations whose result the user approved.

## Risks

- **Prompt injection through provider content.** Bounded by the leader's tools: plans need the user's approval, checks run only allowlisted commands, merges only touch the orchestration branch. The gateway also caps result sizes.
- **Private content in the log.** Results are stored raw in the event log, on the host where the core runs; in remote mode, on the server.
- **Cost hidden inside a provider.** When a provider calls models itself, Orquestra sees only the call's duration, not its cost.
- **Long calls hold the leader.** While a provider tool runs, the leader is inside one tool call and cannot answer workers or accept results; notices reach it after that step.

## To verify before a spec

- Gateway: an `rmcp` client against an HTTP provider and a stdio provider; forwarding progress from a slow provider.
- The longest tool name each agent CLI accepts, given the `mcp__orquestra__<provider>_<tool>` form.
- Only if A is chosen: per-tool allow rules `mcp__<server>__<tool>` with `--permission-prompts=none`, and whether `${VAR}` is expanded inside a `--mcp-config` file.

## If adopted

A new requirement in the PRD scope table, a `CONSTRAINTS.md` line on provider credentials and read-only tools, and a plan and spec for the phase that builds it.
