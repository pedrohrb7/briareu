import type { UserConfigNotes } from "../../bindings/UserConfigNotes";
import { Notice } from "../../ui/Notice";
import { visibleText } from "../diff/diffModel";
import styles from "./MineWarning.module.css";
import {
  andMore,
  MINE_CONTEXT,
  MINE_HOOK_REWRITE,
  MINE_HOOKS,
  MINE_LEFT_OUT,
  MINE_LEFT_OUT_GENERIC,
  MINE_LOCAL_SETTINGS,
  MINE_MCP,
  MINE_MEMORY,
  MINE_PERMISSION_MODE,
  MINE_PERMISSION_RULES,
  MINE_PLUGIN_AGENTS,
  MINE_REFUSALS,
  MINE_REFUSALS_REMOTES,
  MINE_SANDBOX,
  MINE_SUBAGENTS,
  MINE_TITLE,
} from "./messages";

interface MineWarningProps {
  /** What Mine leaves out for the chosen repository; `null` until the repository check lands. */
  notes: UserConfigNotes | null;
  /** Whether git remotes are allowed: it changes what Briareu still refuses. */
  gitRemotes: boolean;
  className?: string;
}

/** Names in mono, cut at the core's limit, with "and N more" when there are more. */
function Names({ names, more }: { names: readonly string[]; more: number }) {
  return (
    <ul className={styles.names}>
      {names.map((name) => (
        <li key={name}>{visibleText(name)}</li>
      ))}
      {more > 0 ? <li className={styles.more}>{andMore(more)}</li> : null}
    </ul>
  );
}

/**
 * The warning under the Agent configuration control while a role loads the user's configuration:
 * what that decides (the allowlist, hooks, sandbox, memory, MCP servers), what Briareu still
 * refuses, and what does not load. A static list: the live region around it is the caller's, so a
 * screen reader hears the title once.
 */
export function MineWarning({ notes, gitRemotes, className }: MineWarningProps) {
  const leftOut = notes !== null && notes.left_out.length > 0;
  const subagents = notes !== null && notes.isolated_agents.length > 0;
  return (
    <Notice tone="warning" title={MINE_TITLE} {...(className === undefined ? {} : { className })}>
      <ul className={styles.list} aria-live="off">
        <li>{MINE_PERMISSION_RULES}</li>
        <li>{MINE_HOOKS}</li>
        <li>{MINE_SANDBOX}</li>
        <li>{MINE_MEMORY}</li>
        <li>{MINE_MCP}</li>
        <li>{MINE_PERMISSION_MODE}</li>
        <li>{gitRemotes ? MINE_REFUSALS_REMOTES : MINE_REFUSALS}</li>
        <li>
          {leftOut ? (
            <>
              {MINE_LEFT_OUT}
              <Names names={notes.left_out} more={notes.left_out_more} />
            </>
          ) : (
            MINE_LEFT_OUT_GENERIC
          )}
        </li>
        {notes !== null && !notes.local_settings_load ? <li>{MINE_LOCAL_SETTINGS}</li> : null}
        <li>{MINE_CONTEXT}</li>
        <li>{MINE_HOOK_REWRITE}</li>
        <li>
          {subagents ? (
            <>
              {MINE_SUBAGENTS}
              <Names names={notes.isolated_agents} more={notes.isolated_agents_more} />
            </>
          ) : null}
          {MINE_PLUGIN_AGENTS}
        </li>
      </ul>
    </Notice>
  );
}
