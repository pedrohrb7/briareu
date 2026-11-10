import { useEffect, useRef, useState } from "react";

import { copyText } from "../lib/clipboard";
import { Button } from "./Button";
import { cx } from "./cx";
import { CheckIcon, CopyIcon } from "./icons";
import { useToast } from "./toastContext";
import styles from "./CopyButton.module.css";

const FEEDBACK_MS = 2000;

interface CopyButtonProps {
  /** What is copied. */
  value: string;
  /** The accessible name, naming the thing copied: "Copy worktree path". */
  label: string;
  /**
   * `icon` is a small icon button beside a value, `inline` a smaller one for a definition list;
   * `button` is a labelled button for a footer; `text` a small quiet button with `text` as its
   * words, inside a command box.
   */
  variant?: "icon" | "inline" | "button" | "text";
  /** The visible words of the `text` variant ("Copy"); `label` stays its accessible name. */
  text?: string;
}

/**
 * A small icon button that copies `value` and says so: the icon turns into a check for a moment
 * and a polite live region announces it. A refused copy shows an error toast.
 */
export function CopyButton({ value, label, variant = "icon", text }: CopyButtonProps) {
  const toasts = useToast();
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  useEffect(
    () => () => {
      clearTimeout(timer.current);
    },
    [],
  );

  async function copy(): Promise<void> {
    if (await copyText(value)) {
      setCopied(true);
      clearTimeout(timer.current);
      timer.current = setTimeout(() => {
        setCopied(false);
      }, FEEDBACK_MS);
    } else {
      toasts.push({ tone: "error", message: "Could not copy to the clipboard." });
    }
  }

  return (
    <span className={cx(styles.copy, variant === "inline" && styles.inline)}>
      {variant === "text" ? (
        <Button
          variant="ghost"
          size="sm"
          aria-label={label}
          title={label}
          {...(copied ? { icon: <CheckIcon /> } : {})}
          onClick={() => {
            void copy();
          }}
        >
          {text}
        </Button>
      ) : variant !== "button" ? (
        <Button
          variant="ghost"
          size="sm"
          aria-label={label}
          title={label}
          icon={copied ? <CheckIcon /> : <CopyIcon />}
          onClick={() => {
            void copy();
          }}
        />
      ) : (
        <Button
          icon={copied ? <CheckIcon /> : <CopyIcon />}
          onClick={() => {
            void copy();
          }}
        >
          {label}
        </Button>
      )}
      <span className="visually-hidden" role="status">
        {copied ? "Copied to the clipboard." : ""}
      </span>
    </span>
  );
}
