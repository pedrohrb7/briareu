import type { SandboxSupport } from "../../bindings/SandboxSupport";
import { Dot } from "../../ui/Dot";
import { Switch } from "../../ui/Switch";
import { cx } from "../../ui/cx";
import {
  GIT_REMOTES_LABEL,
  GIT_REMOTES_WHAT,
  sandboxReason,
  SKIP_PROMPTS_LABEL,
  SKIP_PROMPTS_LIMIT,
  SKIP_PROMPTS_NEVER_LEADER,
  SKIP_PROMPTS_WHAT,
} from "./messages";
import styles from "./PermissionSettings.module.css";

interface PermissionSettingsProps {
  /** `leader` stacks the two switches and says the leader never skips prompts; `manual` puts them side by side. */
  variant: "leader" | "manual";
  skipPrompts: boolean;
  onSkipPrompts: (value: boolean) => void;
  gitRemotes: boolean;
  onGitRemotes: (value: boolean) => void;
  /** Whether Claude Code's sandbox can run here: without it skip-prompts is off, with the reason (decision 1). */
  sandbox: SandboxSupport;
}

/**
 * The two switches next to the commands a worker may run: **Let workers skip permission prompts**
 * (what it allows, what stays blocked and that the blocking has limits, rule 2d; disabled with the
 * reason where the sandbox cannot run) and **Let agents use git remotes** (off by default, rule 2c).
 */
export function PermissionSettings({
  variant,
  skipPrompts,
  onSkipPrompts,
  gitRemotes,
  onGitRemotes,
  sandbox,
}: PermissionSettingsProps) {
  const unavailable = sandboxReason(sandbox);
  return (
    <div className={cx(styles.settings, variant === "manual" && styles.manual)}>
      <Switch
        align="top"
        label={SKIP_PROMPTS_LABEL}
        checked={unavailable === null && skipPrompts}
        disabled={unavailable !== null}
        onChange={onSkipPrompts}
        hint={
          <span className={styles.lines}>
            {unavailable === null ? (
              <>
                <span>
                  {variant === "leader" ? `${SKIP_PROMPTS_WHAT} ${SKIP_PROMPTS_NEVER_LEADER}` : SKIP_PROMPTS_WHAT}
                </span>{" "}
                <span>{SKIP_PROMPTS_LIMIT}</span>
              </>
            ) : (
              <>
                <span className={styles.reason}>
                  <Dot kind="warning" />
                  {unavailable.reason}
                </span>{" "}
                {unavailable.advice === null ? null : <span>{unavailable.advice}</span>}
              </>
            )}
          </span>
        }
      />
      <Switch
        align="top"
        label={GIT_REMOTES_LABEL}
        checked={gitRemotes}
        onChange={onGitRemotes}
        hint={GIT_REMOTES_WHAT}
      />
    </div>
  );
}
