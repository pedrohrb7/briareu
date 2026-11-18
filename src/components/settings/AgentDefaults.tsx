import { useId, useState } from "react";

import type { AgentDefaults as AgentDefaultsValue } from "../../bindings/AgentDefaults";
import type { ConfigSource } from "../../bindings/ConfigSource";
import { useAppStore, useAppStoreApi } from "../../hooks/useAppStore";
import { cx } from "../../ui/cx";
import { Segmented } from "../../ui/Segmented";
import { useToast } from "../../ui/toastContext";
import styles from "./AgentDefaults.module.css";
import {
  AGENTS_HINT,
  AGENTS_LABEL,
  AGENTS_LEADER_LABEL,
  AGENTS_LOADING,
  AGENTS_SAVE_FAILED,
  AGENTS_WORKERS_LABEL,
  CONFIG_SOURCE_TEXT,
} from "./messages";

type Role = keyof AgentDefaultsValue;

const SOURCES: readonly ConfigSource[] = ["isolated", "mine"];
const OPTIONS = SOURCES.map((value) => ({ value, label: CONFIG_SOURCE_TEXT[value] }));

/**
 * The Agents section of Settings: which configuration new orchestrations start with, per role.
 * A choice shows at once and is saved at once; when saving fails the row goes back to the stored
 * value and a toast says so (the stored value is `appInfo.agent_defaults`, the one place it is read).
 */
export function AgentDefaults() {
  const stored = useAppStore((state) => state.appInfo?.agent_defaults ?? null);
  const store = useAppStoreApi();
  const toasts = useToast();
  const [pending, setPending] = useState<Partial<AgentDefaultsValue>>({});
  const id = useId();

  const shown =
    stored === null ? null : { leader: pending.leader ?? stored.leader, workers: pending.workers ?? stored.workers };

  const choose = (role: Role, value: ConfigSource) => {
    if (shown === null) {
      return;
    }
    const next = { ...shown, [role]: value };
    setPending((current) => ({ ...current, [role]: value }));
    const settle = () => {
      setPending((current) => {
        if (current[role] !== value) {
          return current;
        }
        return { ...current, [role]: undefined };
      });
    };
    store.setAgentDefaults(next).then(settle, () => {
      settle();
      toasts.push({ tone: "error", message: AGENTS_SAVE_FAILED });
    });
  };

  const rows: readonly { role: Role; label: string }[] = [
    { role: "leader", label: AGENTS_LEADER_LABEL },
    { role: "workers", label: AGENTS_WORKERS_LABEL },
  ];

  return (
    <section className={styles.section} aria-labelledby={`${id}-agents`}>
      <h2 id={`${id}-agents`} className={cx("label", styles.sectionLabel)}>
        {AGENTS_LABEL}
      </h2>
      <div className={styles.group}>
        {shown === null ? (
          <p className={styles.note} role="status">
            {AGENTS_LOADING}
          </p>
        ) : (
          <>
            {rows.map(({ role, label }) => (
              <div key={role} className={styles.row}>
                <span id={`${id}-${role}`} className={styles.name}>
                  {label}
                </span>
                <Segmented
                  labelledBy={`${id}-${role}`}
                  options={OPTIONS}
                  value={shown[role]}
                  onChange={(value) => {
                    choose(role, value);
                  }}
                />
              </div>
            ))}
            <p className={styles.note}>{AGENTS_HINT}</p>
          </>
        )}
      </div>
    </section>
  );
}
