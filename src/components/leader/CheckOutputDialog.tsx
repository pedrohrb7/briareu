import { useEffect, useState } from "react";

import type { CheckCommandView } from "../../bindings/CheckCommandView";
import type { WorkerId } from "../../bindings/WorkerId";
import { useAppStoreApi } from "../../hooks/useAppStore";
import { Button } from "../../ui/Button";
import { Dialog } from "../../ui/Dialog";
import { FieldError } from "../../ui/Field";
import { Spinner } from "../../ui/Spinner";
import { CLOSE_OUTPUT, checkOutputTitle, LOADING_OUTPUT, OUTPUT_EMPTY, OUTPUT_FAILED, OUTPUT_CUT } from "./messages";
import styles from "./SummaryReview.module.css";

interface CheckOutputDialogProps {
  /** The command whose output to show; `null` keeps the dialog closed. */
  command: CheckCommandView | null;
  /** The leader's worker: its log holds the full output (`output_seq`). */
  leaderId: WorkerId | undefined;
  onClose: () => void;
}

type Loaded = { status: "ready"; text: string; cut: boolean } | { status: "loading" } | { status: "error"; message: string };

/**
 * A check command's output. The summary holds its last 4 KiB; when that is cut, the leader's log
 * entry has the rest (its own tail, at most 1 MiB), fetched when the dialog opens.
 */
export function CheckOutputDialog({ command, leaderId, onClose }: CheckOutputDialogProps) {
  return command === null ? null : <Surface command={command} leaderId={leaderId} onClose={onClose} />;
}

function Surface({ command, leaderId, onClose }: Omit<CheckOutputDialogProps, "command"> & { command: CheckCommandView }) {
  const store = useAppStoreApi();
  const seq = command.output_seq;
  const whole = command.output_truncated && seq !== null && leaderId !== undefined ? { seq, leaderId } : null;
  const wholeSeq = whole?.seq;
  const wholeLeader = whole?.leaderId;
  const [loaded, setLoaded] = useState<Loaded>(() =>
    whole !== null ? { status: "loading" } : { status: "ready", text: command.output, cut: command.output_truncated },
  );

  useEffect(() => {
    if (wholeSeq === undefined || wholeLeader === undefined) {
      return;
    }
    let current = true;
    store.getFullEntry(wholeLeader, wholeSeq).then(
      (entry) => {
        if (!current) {
          return;
        }
        const body = entry.body;
        const record = body.source === "orchestrator" ? body.record : null;
        setLoaded(
          record?.kind === "check_command_finished"
            ? { status: "ready", text: record.output, cut: record.output_truncated }
            : { status: "ready", text: command.output, cut: true },
        );
      },
      (error: unknown) => {
        if (current) {
          setLoaded({ status: "error", message: error instanceof Error ? error.message : String(error) });
        }
      },
    );
    return () => {
      current = false;
    };
  }, [store, wholeLeader, wholeSeq, command.output]);

  return (
    <Dialog
      open
      size="wide"
      title={checkOutputTitle(command.command)}
      onClose={onClose}
      footer={<Button onClick={onClose}>{CLOSE_OUTPUT}</Button>}
    >
      {loaded.status === "loading" ? (
        <p className={styles.quiet} role="status">
          <Spinner /> {LOADING_OUTPUT}
        </p>
      ) : loaded.status === "error" ? (
        <FieldError>{`${OUTPUT_FAILED} ${loaded.message}`}</FieldError>
      ) : (
        <>
          {loaded.cut ? <p className={styles.quiet}>{OUTPUT_CUT}</p> : null}
          <pre className={styles.output}>{loaded.text === "" ? OUTPUT_EMPTY : loaded.text}</pre>
        </>
      )}
    </Dialog>
  );
}
