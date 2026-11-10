import { useState, type KeyboardEvent, type SyntheticEvent } from "react";

import type { QuestionView } from "../../bindings/QuestionView";
import { useAppStore, useAppStoreApi } from "../../hooks/useAppStore";
import { useNow } from "../../hooks/useNow";
import { formatNumber, formatSpan } from "../../lib/format";
import { toApiCallError } from "../../lib/transport";
import { DEFAULT_LIMITS } from "../../lib/validation";
import { Button } from "../../ui/Button";
import { Dot } from "../../ui/Dot";
import { LinkButton } from "../../ui/LinkButton";
import { TextField } from "../../ui/TextField";
import {
  ANSWER_EMPTY,
  ANSWER_FAILED,
  ANSWER_LABEL,
  ANSWER_PLACEHOLDER,
  ANSWER_SEND,
  answerTooLong,
  ASKS,
  askedThroughLeader,
  LEADER_SUGGESTS,
  originalQuestion,
  SUGGESTS,
  THE_LEADER,
  USE_SUGGESTION,
  waitingFor,
} from "./messages";
import styles from "./NeedsYou.module.css";

interface QuestionCardProps {
  /** The question addressed to the user. */
  question: QuestionView;
  /** The worker's own question when the leader forwards it; `null` otherwise. */
  origin: QuestionView | null;
  /** The answer typed so far, kept by the inbox so that collapsing it does not lose the text. */
  draft: string;
  onDraftChange: (text: string) => void;
  /** Shown in another place than the orchestration (Home): the goal it belongs to. */
  goal?: string;
}

function Waiting({ since }: { since: number }) {
  const now = useNow();
  return <>{waitingFor(formatSpan(now - since))}</>;
}

/**
 * One question, open, as running.html and states.html draw it: who asks, the question, the
 * leader's suggestion with "Use suggestion", and the answer box. Enter or Ctrl+Enter sends.
 */
export function QuestionCard({ question, origin, draft, onDraftChange, goal }: QuestionCardProps) {
  const store = useAppStoreApi();
  const limit = useAppStore((state) => state.appInfo?.limits.answer_max ?? DEFAULT_LIMITS.answer_max);
  const [tried, setTried] = useState(false);
  const [pending, setPending] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);

  const asker = origin?.asked_by ?? question.asked_by;
  const worker = asker.role === "worker";
  const title = worker ? (asker.subtask_title ?? THE_LEADER) : THE_LEADER;
  const trimmed = draft.trim();
  const problem = trimmed === "" ? ANSWER_EMPTY : Array.from(trimmed).length > limit ? answerTooLong(formatNumber(limit)) : null;
  // The worker's words, when the leader put the question to the user differently.
  const original = origin !== null && origin.question.trim() !== question.question.trim() ? origin.question : null;

  async function send(event?: SyntheticEvent): Promise<void> {
    event?.preventDefault();
    if (pending) {
      return;
    }
    if (problem !== null) {
      setTried(true);
      return;
    }
    setPending(true);
    setFailure(null);
    try {
      await store.answerQuestion({ question_id: question.id, answer: trimmed });
      onDraftChange("");
    } catch (raw) {
      setFailure(`${ANSWER_FAILED} ${toApiCallError(raw).error.message}`);
    } finally {
      setPending(false);
    }
  }

  function onKeyDown(event: KeyboardEvent<HTMLInputElement>): void {
    if (event.key === "Enter") {
      void send(event);
    }
  }

  return (
    <div className={styles.card}>
      <div className={styles.head}>
        <Dot kind={worker ? "waiting" : "accent"} />
        <span className={styles.headText}>
          <span className={styles.title}>{title}</span> {origin === null ? ASKS : askedThroughLeader}
        </span>
        {goal === undefined ? null : (
          <span className={styles.goal} title={goal}>
            &middot; {goal}
          </span>
        )}
        <span className={styles.grow} />
        <span className={styles.quiet}>
          <span className="tabular">
            <Waiting since={question.created_at} />
          </span>
        </span>
      </div>
      <p className={styles.quote}>{question.question}</p>
      {question.context === null || question.context.trim() === "" ? null : <p className={styles.secondary}>{question.context}</p>}
      {original === null ? null : (
        <p className={styles.secondary}>
          <span className={styles.quietInline}>{originalQuestion(title)}</span> {original}
        </p>
      )}
      {question.suggestion === null || question.suggestion.trim() === "" ? null : (
        <p className={styles.secondary}>
          {origin === null ? SUGGESTS : LEADER_SUGGESTS} {question.suggestion}{" "}
          <LinkButton
            className={styles.inlineLink}
            onClick={() => {
              onDraftChange(question.suggestion ?? "");
              setTried(false);
            }}
          >
            {USE_SUGGESTION}
          </LinkButton>
        </p>
      )}
      <form className={styles.answer} onSubmit={(event) => void send(event)}>
        <TextField
          label={ANSWER_LABEL}
          labelHidden
          tone="inset"
          placeholder={ANSWER_PLACEHOLDER}
          value={draft}
          data-needs-focus=""
          error={failure ?? (tried && problem !== null ? problem : undefined)}
          onChange={(event) => {
            onDraftChange(event.target.value);
            setFailure(null);
          }}
          onKeyDown={onKeyDown}
          className={styles.answerInput}
        />
        <Button type="submit" variant="primary" pending={pending} className={styles.answerSend}>
          {ANSWER_SEND}
        </Button>
      </form>
    </div>
  );
}
