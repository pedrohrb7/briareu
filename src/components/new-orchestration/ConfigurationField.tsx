import { useId, type ReactNode } from "react";

import type { ConfigSource } from "../../bindings/ConfigSource";
import type { UserConfigNotes } from "../../bindings/UserConfigNotes";
import type { ConfigChoice, EffectiveSource, EffectiveSources } from "../../lib/newOrchestrationForm";
import { FieldError } from "../../ui/Field";
import { LinkButton } from "../../ui/LinkButton";
import { Segmented, type SegmentedOption } from "../../ui/Segmented";
import { cx } from "../../ui/cx";
import styles from "./ConfigurationField.module.css";
import {
  CONFIG_ISOLATED,
  CONFIG_ISOLATED_HINT,
  CONFIG_JOIN,
  CONFIG_LABEL,
  CONFIG_LEADER_ROLE,
  CONFIG_MINE,
  CONFIG_MINE_HINT,
  CONFIG_SPLIT,
  CONFIG_WORKERS_ROLE,
  configUnsupported,
} from "./messages";
import { MineWarning } from "./MineWarning";

const OPTIONS: readonly SegmentedOption<ConfigSource>[] = [
  { value: "isolated", label: CONFIG_ISOLATED },
  { value: "mine", label: CONFIG_MINE },
];

type Role = "leader" | "workers";

interface ConfigurationFieldProps {
  /** `leader` can split into Leader and Workers rows; `manual` has one control, for the workers. */
  variant: "leader" | "manual";
  /** What the form holds; the sources shown come from `sources`. */
  config: ConfigChoice;
  /** What each role really runs with (`effectiveSources`), so a forced Isolated is what shows. */
  sources: EffectiveSources;
  /** Until the app info lands the control shows the Isolated default, disabled. */
  loading: boolean;
  /** The label of each role's CLI, for the reason a role cannot load Mine. */
  cli: Record<Role, string>;
  /** A field error from the core, per role. */
  errors: Partial<Record<Role, string>>;
  /** What Mine leaves out here; `null` until the repository check lands. */
  notes: UserConfigNotes | null;
  gitRemotes: boolean;
  onChange: (role: Role | "both", value: ConfigSource) => void;
  onSplit: () => void;
  onJoin: () => void;
}

/**
 * The Agent configuration control of both forms (rules 5, 6 and 14 of the plan): Isolated or Mine,
 * one control for both roles or, once split, a Leader and a Workers row. A role whose CLI cannot
 * load Mine shows Isolated with Mine unavailable and the reason. The Mine warning sits under it
 * while any role is Mine, in a polite live region.
 */
export function ConfigurationField({
  variant,
  config,
  sources,
  loading,
  cli,
  errors,
  notes,
  gitRemotes,
  onChange,
  onSplit,
  onJoin,
}: ConfigurationFieldProps) {
  const id = useId();
  const labelId = `${id}-label`;
  const hintsId = `${id}-hints`;
  const leader = sources.leader;
  const forced = (leader?.forcedIsolated ?? false) || sources.workers.forcedIsolated;
  const minePicked = sources.workers.source === "mine" || leader?.source === "mine";
  // A forced role needs its own row to say why; so does a split the user asked for.
  const rows = variant === "leader" && (config.separate || forced);
  const joinedError = errors.leader ?? errors.workers;

  const roles: { role: Role; label: string; shown: EffectiveSource }[] = [];
  if (leader !== null) {
    roles.push({ role: "leader", label: CONFIG_LEADER_ROLE, shown: leader });
  }
  roles.push({ role: "workers", label: CONFIG_WORKERS_ROLE, shown: sources.workers });

  const control = (
    role: Role | "both",
    shown: EffectiveSource,
    labelledBy: string,
    describedBy: string,
  ): ReactNode => (
    <Control
      shown={shown}
      loading={loading}
      labelledBy={labelledBy}
      describedBy={describedBy}
      onChange={(value) => {
        onChange(role, value);
      }}
    />
  );

  const hint = (source: ConfigSource, text: string, label: string) => (
    <p className={cx(styles.hint, (source === "mine") === minePicked && styles.current)}>
      <span className={styles.hintName}>{label}</span> {text}
    </p>
  );

  return (
    <div className={cx(styles.root, variant === "leader" && styles.leader)}>
      <div className={styles.field} role="group" aria-labelledby={labelId}>
        <div className={styles.head}>
          <span id={labelId} className={styles.label}>
            {CONFIG_LABEL}
          </span>
          <span className={styles.grow} />
          {variant === "leader" && !loading ? (
            config.separate ? (
              <LinkButton onClick={onJoin}>{CONFIG_JOIN}</LinkButton>
            ) : forced ? null : (
              <LinkButton onClick={onSplit}>{CONFIG_SPLIT}</LinkButton>
            )
          ) : null}
        </div>
        {rows ? (
          <div className={styles.roles}>
            {roles.map(({ role, label, shown }) => {
              const roleId = `${id}-${role}`;
              const whyId = `${roleId}-why`;
              const errorId = `${roleId}-error`;
              const error = errors[role];
              return (
                <RoleRow key={role} id={roleId} label={label}>
                  {control(
                    role,
                    shown,
                    roleId,
                    [shown.forcedIsolated ? whyId : null, error === undefined ? null : errorId, hintsId]
                      .filter((part) => part !== null)
                      .join(" "),
                  )}
                  {shown.forcedIsolated ? (
                    <p id={whyId} className={styles.why}>
                      {configUnsupported(cli[role])}
                    </p>
                  ) : null}
                  {error === undefined ? null : (
                    <div className={styles.rowError}>
                      <FieldError id={errorId}>{error}</FieldError>
                    </div>
                  )}
                </RoleRow>
              );
            })}
          </div>
        ) : (
          <>
            <div className={styles.single}>
              {control(
                variant === "manual" ? "workers" : "both",
                sources.workers,
                labelId,
                [sources.workers.forcedIsolated ? `${id}-why` : null, joinedError === undefined ? null : `${id}-error`, hintsId]
                  .filter((part) => part !== null)
                  .join(" "),
              )}
            </div>
            {sources.workers.forcedIsolated ? (
              <p id={`${id}-why`} className={styles.why}>
                {configUnsupported(cli.workers)}
              </p>
            ) : null}
            {joinedError === undefined ? null : <FieldError id={`${id}-error`}>{joinedError}</FieldError>}
          </>
        )}
        <div id={hintsId} className={styles.hints}>
          {hint("isolated", CONFIG_ISOLATED_HINT, CONFIG_ISOLATED)}
          {hint("mine", CONFIG_MINE_HINT, CONFIG_MINE)}
        </div>
      </div>
      {/* Always mounted, so a screen reader hears the warning appear; the list inside is not announced. */}
      <div role="status">
        {minePicked ? <MineWarning notes={notes} gitRemotes={gitRemotes} className={styles.warning} /> : null}
      </div>
    </div>
  );
}

/** One role's row: its name, the control, and what is said under it (in the control's column). */
function RoleRow({ id, label, children }: { id: string; label: string; children: ReactNode }) {
  return (
    <div className={styles.role}>
      <span id={id} className={styles.roleName}>
        {label}
      </span>
      {children}
    </div>
  );
}

interface ControlProps {
  shown: EffectiveSource;
  loading: boolean;
  labelledBy: string;
  describedBy: string;
  onChange: (value: ConfigSource) => void;
}

/**
 * One Isolated or Mine control. While loading it is disabled; for a role whose CLI cannot load
 * Mine the Mine segment is unavailable (a disabled option).
 */
function Control({ shown, loading, labelledBy, describedBy, onChange }: ControlProps) {
  const options: readonly SegmentedOption<ConfigSource>[] = shown.forcedIsolated
    ? OPTIONS.map((option) => (option.value === "mine" ? { ...option, disabled: true } : option))
    : OPTIONS;
  const segmented = (
    <div className={styles.control}>
      <Segmented
        options={options}
        value={shown.source}
        labelledBy={labelledBy}
        describedBy={describedBy}
        onChange={onChange}
      />
    </div>
  );
  // A disabled fieldset disables every button inside it: the loading state.
  return loading ? (
    <fieldset className={styles.loading} disabled>
      {segmented}
    </fieldset>
  ) : (
    segmented
  );
}
