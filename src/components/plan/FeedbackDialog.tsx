import { useState, type KeyboardEvent } from "react";

import { DEFAULT_LIMITS } from "../../lib/validation";
import { formatNumber } from "../../lib/format";
import { Button } from "../../ui/Button";
import { Dialog } from "../../ui/Dialog";
import { TextArea } from "../../ui/TextArea";
import {
  FEEDBACK_EMPTY,
  FEEDBACK_HINT,
  FEEDBACK_KEEP,
  FEEDBACK_LABEL,
  FEEDBACK_PLACEHOLDER,
  FEEDBACK_TITLE,
  feedbackTooLong,
  SEND_FEEDBACK,
} from "./messages";

interface FeedbackDialogProps {
  open: boolean;
  /** The text typed so far, kept by the caller so that closing the dialog does not lose it. */
  text: string;
  onTextChange: (text: string) => void;
  /** At most this many characters (`limits.feedback_max`). */
  limit?: number;
  pending: boolean;
  /** The reason the last send failed. */
  error: string | null;
  onSend: (text: string) => void;
  onClose: () => void;
}

/** Feedback for the leader, who then proposes another plan: required text, Ctrl+Enter sends. */
export function FeedbackDialog({ open, text, onTextChange, limit = DEFAULT_LIMITS.feedback_max, pending, error, onSend, onClose }: FeedbackDialogProps) {
  const [tried, setTried] = useState(false);
  const trimmed = text.trim();
  const problem =
    trimmed === "" ? FEEDBACK_EMPTY : Array.from(trimmed).length > limit ? feedbackTooLong(formatNumber(limit)) : undefined;

  function send(): void {
    if (pending) {
      return;
    }
    if (problem !== undefined) {
      setTried(true);
      return;
    }
    onSend(trimmed);
  }

  function onKeyDown(event: KeyboardEvent<HTMLTextAreaElement>): void {
    if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      send();
    }
  }

  return (
    <Dialog
      open={open}
      title={FEEDBACK_TITLE}
      onClose={() => {
        if (!pending) {
          onClose();
        }
      }}
      footer={
        <>
          <Button variant="ghost" onClick={onClose} disabled={pending}>
            {FEEDBACK_KEEP}
          </Button>
          <Button variant="primary" pending={pending} onClick={send}>
            {SEND_FEEDBACK}
          </Button>
        </>
      }
    >
      <TextArea
        label={FEEDBACK_LABEL}
        hint={FEEDBACK_HINT}
        placeholder={FEEDBACK_PLACEHOLDER}
        rows={5}
        value={text}
        error={error ?? (tried ? problem : undefined)}
        onChange={(event) => {
          onTextChange(event.target.value);
        }}
        onKeyDown={onKeyDown}
      />
    </Dialog>
  );
}
