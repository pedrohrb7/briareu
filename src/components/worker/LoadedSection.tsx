import { useId, useState } from "react";

import type { LoadedConfig } from "../../bindings/LoadedConfig";
import type { LoadedMcpServer } from "../../bindings/LoadedMcpServer";
import type { McpState } from "../../bindings/McpState";
import type { WorkerView } from "../../bindings/WorkerView";
import { formatNumber } from "../../lib/format";
import { cx } from "../../ui/cx";
import type { DotKind } from "../../ui/Dot";
import { LinkButton } from "../../ui/LinkButton";
import { StatusText, type StatusTone } from "../../ui/StateText";
import { visibleText } from "../diff/diffModel";
import styles from "./LoadedSection.module.css";
import {
  LOADED_AGENTS,
  LOADED_BRIAREU,
  LOADED_BUILT_IN,
  LOADED_EMPTY,
  LOADED_ISOLATED,
  LOADED_LABEL,
  LOADED_NOT_REPORTED,
  LOADED_NOT_STARTED,
  LOADED_PLUGINS,
  LOADED_SERVERS,
  LOADED_SERVERS_NOTE,
  LOADED_SHOW_FEWER,
  LOADED_SKILLS,
  loadedShowAll,
  mcpStateWords,
} from "./messages";

/** Names shown in a group before **Show all N**. */
export const LOADED_VISIBLE_NAMES = 8;

/** Each server state's dot and the color of its words. */
const SERVER_STATE: Record<McpState, { dot: DotKind; tone: StatusTone }> = {
  connected: { dot: "success", tone: "success" },
  pending: { dot: "info", tone: "info" },
  needs_auth: { dot: "warning", tone: "warning" },
  failed: { dot: "danger", tone: "danger" },
  disabled: { dot: "idle", tone: "quiet" },
  other: { dot: "idle", tone: "quiet" },
};

/** Briareu's own server is the one the core attaches (origin `launch`); the others are the user's. */
function isBriareu(server: LoadedMcpServer): boolean {
  return server.name === "briareu" && server.origin === "launch";
}

/** The servers as listed, with Briareu's own last. */
function orderedServers(servers: readonly LoadedMcpServer[]): LoadedMcpServer[] {
  return [...servers.filter((server) => !isBriareu(server)), ...servers.filter(isBriareu)];
}

function GroupHead({ id, title, count }: { id: string; title: string; count: number }) {
  return (
    <div className={styles.head} id={id}>
      <span>{title}</span>{" "}
      <span className={cx(styles.count, "tabular")}>{formatNumber(count)}</span>
    </div>
  );
}

interface NamesGroupProps {
  title: string;
  /** Each name with an optional note after it ("built in"). */
  items: readonly { name: string; note?: string }[];
}

/** A group of names in monospace: the first eight, then **Show all N** and **Show fewer**. */
function NamesGroup({ title, items }: NamesGroupProps) {
  const head = useId();
  const [all, setAll] = useState(false);
  if (items.length === 0) {
    return null;
  }
  const cut = items.length > LOADED_VISIBLE_NAMES;
  const shown = all || !cut ? items : items.slice(0, LOADED_VISIBLE_NAMES);
  return (
    <div className={styles.group}>
      <GroupHead id={head} title={title} count={items.length} />
      <p className={styles.names}>
        {shown.map((item, index) => (
          // Names can repeat (a skill and an agent of one name are in different groups, but a plugin can list one twice).
          <span key={`${String(index)}-${item.name}`}>
            {item.name}
            {item.note === undefined ? null : (
              <>
                {" "}
                <span className={styles.note}>{item.note}</span>
              </>
            )}
            {index < shown.length - 1 ? ", " : null}
          </span>
        ))}
      </p>
      {cut ? (
        <LinkButton
          className={styles.toggle}
          aria-expanded={all}
          aria-describedby={head}
          onClick={() => {
            setAll(!all);
          }}
        >
          {all ? LOADED_SHOW_FEWER : loadedShowAll(items.length)}
        </LinkButton>
      ) : null}
    </div>
  );
}

function Servers({ servers }: { servers: readonly LoadedMcpServer[] }) {
  const head = useId();
  if (servers.length === 0) {
    return null;
  }
  return (
    <div className={styles.group}>
      <GroupHead id={head} title={LOADED_SERVERS} count={servers.length} />
      <ul className={styles.servers} aria-labelledby={head}>
        {orderedServers(servers).map((server, index) => {
          const name = isBriareu(server) ? LOADED_BRIAREU : visibleText(server.name);
          const state = SERVER_STATE[server.state];
          return (
            <li key={`${String(index)}-${server.name}`} className={styles.server}>
              <span className={cx("mono", styles.serverName)} title={name}>
                {name}
              </span>
              <StatusText dot={state.dot} tone={state.tone} className={styles.serverState}>
                {visibleText(mcpStateWords(server))}
              </StatusText>
            </li>
          );
        })}
      </ul>
      <p className={styles.serversNote}>{LOADED_SERVERS_NOTE}</p>
    </div>
  );
}

function Report({ config }: { config: LoadedConfig }) {
  const empty =
    config.skills.length === 0 && config.agents.length === 0 && config.plugins.length === 0 && config.mcp_servers.length === 0;
  if (empty) {
    return <p className={styles.none}>{LOADED_EMPTY}</p>;
  }
  return (
    <>
      <NamesGroup title={LOADED_SKILLS} items={config.skills.map((name) => ({ name: visibleText(name) }))} />
      <NamesGroup title={LOADED_AGENTS} items={config.agents.map((name) => ({ name: visibleText(name) }))} />
      <NamesGroup
        title={LOADED_PLUGINS}
        items={config.plugins.map((plugin) => ({
          name: visibleText(plugin.name),
          ...(plugin.builtin ? { note: LOADED_BUILT_IN } : {}),
        }))}
      />
      <Servers servers={config.mcp_servers} />
    </>
  );
}

/** A worker that ended is not going to report anymore. */
function ended(worker: WorkerView): boolean {
  return worker.state === "succeeded" || worker.state === "failed" || worker.state === "cancelled" || worker.state === "interrupted";
}

/**
 * What the agent loaded at start (agent configuration rule 21), in the panel after the facts:
 * nothing for an Isolated agent, a wait for one that has not reported, the report for a Mine
 * agent in four groups, or "Not reported" when it ended without one.
 */
export function LoadedSection({ worker }: { worker: WorkerView }) {
  const heading = useId();
  return (
    <section className={styles.loaded} aria-labelledby={heading}>
      <h3 id={heading} className="label">
        {LOADED_LABEL}
      </h3>
      {worker.config_source === "isolated" ? (
        <p className={styles.none}>{LOADED_ISOLATED}</p>
      ) : worker.loaded !== null ? (
        <Report config={worker.loaded} />
      ) : (
        <p className={styles.none}>{ended(worker) ? LOADED_NOT_REPORTED : LOADED_NOT_STARTED}</p>
      )}
    </section>
  );
}
