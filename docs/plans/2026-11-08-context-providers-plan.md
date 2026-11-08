# Context providers

- **Date:** 2026-11-08
- **Status:** Draft
- **Related spec:** not written yet (`docs/specs/`), after this plan is approved

## Goal

Let the user plug their own knowledge sources (notes, past decisions, conventions, a memory of earlier work) into orchestrations as context providers: MCP servers whose allowed read-only tools the leader, and optionally the workers, can call. Orquestra knows nothing about what a provider is or contains, ships with none, and works exactly as today when none is configured or reachable.

## Context

The leader plans from the repository alone. The reasons behind the code, the user's preferences and what failed before usually live elsewhere, often behind an MCP server the user already runs. The explainer is `docs/concepts/context-providers.md`. The attachment model was decided on 2026-11-08 (`OPEN_QUESTIONS.md`, Resolved, "How do agents use the user's own knowledge sources?"): a gateway. Orquestra connects to each provider as an MCP client and offers the allowed tools on its own MCP server, per role, so agents only ever see Orquestra's server.

This plan builds on phase 2a (`docs/plans/2026-11-08-phase-2a-leader-plan.md`):

- **Orquestra's MCP server:** it already answers `tools/list` per caller (leader, worker).
- **Leader brief:** describes the leader's tools.
- **Event log:** records every tool call.

Context providers extend those three pieces; they do not change how agents are launched.

It also settles the other direction, still open in `OPEN_QUESTIONS.md` ("How do external tools consume finished orchestrations?"): Orquestra pushes nothing anywhere, and external tools read through the public API.

## Scope

**In scope:**

- A per-host configuration of context providers: HTTP and stdio MCP servers, credential by reference, allowed tools, roles, timeout, result size cap, private CA, a note for the leader.
- Checking providers (reachable, tools listed) before an orchestration starts and on demand.
- Choosing which providers an orchestration uses.
- Offering the allowed tools to the leader and, when configured, to the workers of orchestrations with a leader.
- Recording every provider call in the event log and showing it in the leader and worker panels.
- Telling the leader which providers exist, what they are for, and that their content is optional and untrusted.
- The headless CLI: listing and checking providers, choosing them in `orquestra run`.
- The rule for external consumers: read through the public API, no push.

**Out of scope:**

- Editing the provider configuration from the UI. A file first; the UI only shows it (open question 2).
- Writing to providers (any tool that is not read-only) and any write-back path from Orquestra to a provider.
- Manual-mode orchestrations (phase 1): their workers have no Orquestra MCP server to reach.
- OAuth or interactive sign-in to providers: bearer credentials only.
- Non-text tool results (images, embedded resources).
- A post-completion hook for external consumers.
- Managing the agent CLIs' own MCP servers (PRD, Non-goals).

## Business rules

### Configuration

1. A context provider is configured per host (the machine where the core runs) with:
   - a **name**;
   - a **connection**: an HTTP URL, or a stdio command that Orquestra starts;
   - an optional **credential reference**: the name of an environment variable, or a command that prints the credential;
   - the **allowed tools**, an explicit list;
   - the **roles** that may use it: leader, and optionally workers;
   - a **timeout per call**, a **result size cap**, an optional **CA file**, and an optional **note for the leader**.
2. Orquestra ships with no provider. With none configured, nothing in the product changes: no section, no check, no extra tool.
3. A provider name is unique on its host, a lowercase slug, and never `orquestra`. It prefixes the provider's tools (`<name>_<tool>`).
4. Orquestra never stores a provider credential. It reads it from the environment variable or the command each time it connects, keeps it in memory only, never writes it to the log, to a file or to an agent's configuration, and never passes it to an agent process.
5. The configuration lives outside every repository, so a personal provider never ends up in a project's history.

### Availability

6. Before an orchestration starts, Orquestra checks each enabled provider: it connects, authenticates and lists the provider's tools. The new orchestration form and `orquestra providers check` show the result per provider:
   - **available**, with its allowed tools;
   - **unavailable**, with the reason: unreachable, credential missing or refused, certificate not trusted, error;
   - **allowed tools the provider does not list**, as a warning.
7. An unavailable provider never blocks an orchestration. It is skipped, and the orchestration records that it ran without it.
8. Per orchestration, the user can turn any configured provider off. By default every available provider is on, for its configured roles.

### What agents see

9. An agent sees a provider's tool only when all of these hold:
   - the tool is in the provider's allowed list;
   - the provider lists the tool;
   - the provider is on for the orchestration;
   - the agent's role is among the provider's roles.

   The tool appears on Orquestra's own MCP server as `<provider>_<tool>`, with the provider's description.
10. Workers see provider tools only when the provider's roles include workers. The default role is leader only.
11. Orquestra cannot verify that a tool is read-only, so the allowlist is the user's responsibility. The provider check shows each allowed tool's `readOnlyHint` annotation and warns about allowed tools the provider does not mark as read-only.
12. The leader brief lists the providers available to the run, with each provider's MCP instructions (when it sends any) and the user's note. It also says that provider tools are optional, may be missing, and return untrusted text.

### Calls

13. Every provider call is an event in the orchestration's log: who called it, the provider, the tool, the duration, the outcome and the result size. The leader and worker panels show provider calls with the provider's name, and the replay includes them.
14. A call that takes longer than the provider's timeout fails with an error the agent can read. While a call is running, Orquestra keeps the agent's request alive with progress notifications, as it does for `ask_leader`.
15. A result larger than the provider's size cap reaches the agent cut, marked as cut, and still valid for the agent to read.
16. If a provider fails during an orchestration (disconnects, refuses the credential, errors), the call returns an error the agent can act on, and the orchestration continues. The provider shows as unavailable in the orchestration view. Orquestra tries to reconnect on the next call.
17. Provider results are untrusted text: React renders them as text and the CLI escapes them, like every other agent output.
18. Provider content is stored in the event log on the host where the core runs (with remote mode, on the server), like every other agent output.

### External consumers

19. Orquestra pushes nothing to any service. Tools that want finished orchestrations read them through the public API:
    - `orquestra list`, `show` and `log` with `--json` today;
    - the core service's event stream from phase 2.5.

    The generated bindings (`src/bindings/`) are the contract.

## Edge cases

- **Provider slow to answer the check:** the check has its own short timeout. The provider shows "unavailable: timed out" and the orchestration starts without it.
- **Credential environment variable not set:** "unavailable: credential missing (variable `<NAME>`)", without trying to connect.
- **Provider removed from the configuration during an orchestration:** the running orchestration keeps the providers it started with until it ends; new orchestrations no longer see it.
- **Provider adds tools later:** new tools are not offered until the user adds them to the allowed list.
- **Two providers expose a tool with the same name:** no clash, because tool names are prefixed by provider.
- **Provider name equal to `orquestra`, duplicated or not a slug:** the configuration is refused with a message naming the line, and no provider loads until it is fixed.
- **stdio provider that exits:** reported like an unreachable provider; started again at the next check or call.
- **Provider served with a certificate from a private CA without `ca_file`:** "unavailable: certificate not trusted", with a hint about `ca_file`.
- **Leader resumed after a restart:** gets the same providers as before, checked again.
- **Remote host (phase 2.5):** providers are those of the host the orchestration runs on, reachable from it, not from the laptop.

## Approach

**Configuration file:** one file per host, read at start and on demand. The example below only shows the fields; the format and location are open question 1.

```toml
[[provider]]
name = "notes"
url = "https://notes.example.internal/mcp"
token_env = "NOTES_MCP_TOKEN"
tools = ["search", "get_note"]
roles = ["leader"]
timeout_secs = 300
max_result_bytes = 100000
ca_file = "~/certs/internal-ca.crt"
note = "Past decisions and conventions for my projects."
```

**Screens:**

- **New orchestration (with leader):**
  - A "Context providers" section, shown only when at least one provider is configured.
  - One row per provider: status (checking, available, unavailable with the reason), a toggle, and the allowed tools expanded on demand with their read-only marker.
  - A Recheck action.
- **Orchestration view:** the header lists the providers in use. A provider that becomes unavailable during the run shows a warning there.
- **Leader and worker panels:** provider calls appear in the Events tab with the provider's name, the tool, the duration and the outcome.

**Headless CLI:**

- `orquestra providers` lists the configured providers, and `orquestra providers check` checks them (with `--json`).
- The orchestration file accepts `providers: ["notes"]` to choose which providers a run uses. Without it, every available provider is on.

**What the core API is expected to add:**

- listing and checking providers;
- the providers chosen at creation;
- provider call events in the stream.

Provider tools reach the leader and the workers through Orquestra's MCP server, per caller, like the leader tools.

## Risks & mitigations

- **Prompt injection through provider content:**
  - Content is untrusted text.
  - The leader's power is bounded by its tools: plans need the user's approval, checks run only allowlisted commands, merges only touch the orchestration branch.
  - Results are capped.
- **A provider tool that writes:** only tools the user allows by name are offered, the check warns about tools not marked read-only, and there is no write-back path.
- **Credential leakage:** credentials are read on demand, kept in memory only and never passed to agents. The log records the provider and the tool, never headers.
- **Long provider calls hold the leader:** each provider has a timeout, and progress notifications keep the agent alive while it waits.
- **MCP client compatibility:** the gateway uses the official Rust SDK client (`rmcp`), already the server side's SDK. The spec verifies HTTP and stdio providers and progress forwarding against real servers.
- **Private content in the log:** stated in the provider section of the docs. The provider decides what its tools return.

## Open questions

1. **Configuration file format and location:** TOML in the platform config directory, or in the data directory? Editing from the UI later? Recommendation: TOML in the platform config directory, read-only in the UI for now. Editing would fit the agents and integrations screen (PRD O30), and with local profiles (O31) the file may become per profile.
2. **Phase placement:** a phase of its own right after 2a ("2c"), or folded into 2b? Recommendation: its own phase after 2a, since it only needs the leader and its MCP server.
3. **Defaults:** timeout per call, result size cap, check timeout. Recommendation: 300 s, 100 KB, 5 s.
4. **Workers by default:** the plan defaults to leader only. Confirm.
