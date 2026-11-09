import { useState } from "react";

import type { LeaderOption } from "../../bindings/LeaderOption";
import { useAppStoreApi } from "../../hooks/useAppStore";
import { toApiCallError } from "../../lib/transport";
import { cx } from "../../ui/cx";
import { Dot } from "../../ui/Dot";
import { LinkButton } from "../../ui/LinkButton";
import { useToast } from "../../ui/toastContext";
import styles from "./LeaderNote.module.css";
import { LEADER_CHECK_AGAIN, LEADER_CHECK_FAILED, leaderChecking, leaderNotFound, leaderWithoutTools } from "./messages";

/**
 * A visible line under the leader row when the chosen CLI cannot lead, in the style of the
 * repository check, instead of a Start that is disabled without saying why on screen. A CLI that
 * was not found can be looked for again once it is installed. Nothing is drawn when it can lead.
 */
export function LeaderNote({ option }: { option: LeaderOption | undefined }) {
  const store = useAppStoreApi();
  const toast = useToast();
  const [checking, setChecking] = useState(false);

  if (option === undefined || (option.installed && option.supports_tools)) {
    return null;
  }
  if (checking) {
    return (
      <p className={cx(styles.note, styles.checking)} role="status">
        {leaderChecking(option.label)}
      </p>
    );
  }
  if (option.installed) {
    return (
      <p className={styles.note} role="status">
        <Dot kind="warning" />
        {leaderWithoutTools(option.label)}
      </p>
    );
  }

  async function checkAgain(): Promise<void> {
    setChecking(true);
    try {
      await store.refreshAppInfo();
    } catch (raw) {
      toast.push({ tone: "error", message: LEADER_CHECK_FAILED, detail: toApiCallError(raw).error.message });
    } finally {
      setChecking(false);
    }
  }

  return (
    <p className={styles.note} role="status">
      <Dot kind="warning" />
      {leaderNotFound(option.label)}
      <LinkButton
        onClick={() => {
          void checkAgain();
        }}
      >
        {LEADER_CHECK_AGAIN}
      </LinkButton>
    </p>
  );
}
