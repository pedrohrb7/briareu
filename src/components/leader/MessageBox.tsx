import { useId, type KeyboardEvent, type SyntheticEvent } from "react";

import type { LeaderMessageView } from "../../bindings/LeaderMessageView";
import type { OrchestrationId } from "../../bindings/OrchestrationId";
import { useAppStore, useAppStoreApi } from "../../hooks/useAppStore";
import { emptyComposer } from "../../lib/appState";
import { formatClockShort, formatNumber } from "../../lib/format";
import { DEFAULT_LIMITS } from "../../lib/validation";
import { cx } from "../../ui/cx";
import { FieldError } from "../../ui/Field";
import { SendIcon } from "../../ui/icons";
import { Spinner } from "../../ui/Spinner";
import styles from "./MessageBox.module.css";
import {
  MESSAGE_FAILED,
  MESSAGE_LABEL,
  MESSAGE_PLACEHOLDER,
  MESSAGE_SEND,
  MESSAGE_WAITING,
  MESSAGE_WAITING_STOPPED,
  MESSAGES_LABEL,
  messageDelivered,
  messageTooLong,
} from "./messages";

interface MessageBoxProps {
  orchestrationId: OrchestrationId;
  /** Messages by `seq`; the ones the leader has not read yet show above the box. */
  messages: readonly LeaderMessageView[];
  /** The leader is stopped or interrupted: a message waits for it. */
  leaderStopped: boolean;
}

/** The delivery state of a message that is not read yet, as states.html draws it. */
function Delivery({ message, leaderStopped }: { message: LeaderMessageView; leaderStopped: boolean }) {
  if (message.delivered_at !== null) {
    return <span className={styles.state}>{messageDelivered(formatClockShort(message.delivered_at))}</span>;
  }
  return (
    <span className={cx(styles.state, leaderStopped && styles.warn)}>
      {leaderStopped ? MESSAGE_WAITING_STOPPED : MESSAGE_WAITING}
    </span>
  );
}

/**
 * The composer at the bottom of the view (`send_leader_message`). Messages that are not read yet
 * stay above it with their delivery state; read ones are in Activity. Enter or Ctrl+Enter sends.
 */
export function MessageBox({ orchestrationId, messages, leaderStopped }: MessageBoxProps) {
  const store = useAppStoreApi();
  const limit = useAppStore((state) => state.appInfo?.limits.message_max) ?? DEFAULT_LIMITS.message_max;
  // The draft, the pending send and its error belong to this orchestration, in the store.
  const composer = useAppStore((state) => state.composers.get(orchestrationId)) ?? emptyComposer;
  const errorId = useId();
  const { text, pending, error } = composer;
  const trimmed = text.trim();
  const tooLong = Array.from(trimmed).length > limit;
  const canSend = trimmed !== "" && !tooLong && !pending;
  const unread = messages.filter((message) => message.settled_at === null);
  const problem = tooLong ? messageTooLong(formatNumber(limit)) : error === null ? null : `${MESSAGE_FAILED} ${error.message}`;

  function send(): void {
    if (canSend) {
      void store.sendMessageDraft(orchestrationId, trimmed);
    }
  }

  function onSubmit(event: SyntheticEvent): void {
    event.preventDefault();
    send();
  }

  function onKeyDown(event: KeyboardEvent<HTMLInputElement>): void {
    if (event.key === "Enter" && event.ctrlKey) {
      event.preventDefault();
      send();
    }
  }

  return (
    <div className={styles.box}>
      {unread.length === 0 ? null : (
        <ul className={styles.sent} aria-label={MESSAGES_LABEL}>
          {unread.map((message) => (
            <li key={message.id} className={styles.message}>
              <span className={styles.text}>{message.text}</span>
              <Delivery message={message} leaderStopped={leaderStopped} />
            </li>
          ))}
        </ul>
      )}
      <form className={styles.composer} aria-label={MESSAGE_LABEL} onSubmit={onSubmit}>
        <input
          value={text}
          placeholder={MESSAGE_PLACEHOLDER}
          aria-label={MESSAGE_LABEL}
          aria-invalid={tooLong ? true : undefined}
          aria-describedby={problem === null ? undefined : errorId}
          onChange={(event) => {
            store.setMessageDraft(orchestrationId, event.target.value);
          }}
          onKeyDown={onKeyDown}
        />
        <button type="submit" className={styles.send} aria-label={MESSAGE_SEND} title={MESSAGE_SEND} disabled={!canSend}>
          {pending ? <Spinner /> : <SendIcon />}
        </button>
      </form>
      {problem === null ? null : tooLong ? (
        <FieldError id={errorId}>{problem}</FieldError>
      ) : (
        <p id={errorId} className={styles.error} role="alert">
          {problem}
        </p>
      )}
    </div>
  );
}
