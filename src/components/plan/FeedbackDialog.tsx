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

/** The words of the dialog; the plan's feedback by default, the final summary's "Request changes" too. */
export interface FeedbackCopy {
  title: string;
  label: string;
  placeholder: string;
  hint: string;
  empty: string;
  tooLong: (limit: string) => string;
  send: string;
}

const PLAN_COPY: FeedbackCopy = {
  title: FEEDBACK_TITLE,
  label: FEEDBACK_LABEL,
  placeholder: FEEDBACK_PLACEHOLDER,
  hint: FEEDBACK_HINT,
  empty: FEEDBACK_EMPTY,
  tooLong: feedbackTooLong,
  send: SEND_FEEDBACK,
};

interface FeedbackDialogProps {
  open: boolean;
  copy?: FeedbackCopy;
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
export function FeedbackDialog({ open, copy = PLAN_COPY, text, onTextChange, limit = DEFAULT_LIMITS.feedback_max, pending, error, onSend, onClose }: FeedbackDialogProps) {
  const [tried, setTried] = useState(false);
  const trimmed = text.trim();
  const problem =
    trimmed === "" ? copy.empty : Array.from(trimmed).length > limit ? copy.tooLong(formatNumber(limit)) : undefined;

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
      title={copy.title}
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
            {copy.send}
          </Button>
        </>
      }
    >
      <TextArea
        label={copy.label}
        hint={copy.hint}
        placeholder={copy.placeholder}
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
