import { useEffect, useId, useRef, type ReactNode, type RefObject } from "react";
import { createPortal } from "react-dom";

import { cx } from "./cx";
import styles from "./Dialog.module.css";

export type DialogSize =
  | "default"
  | "wide"
  | "apply"
  | "diff"
  | "first-commit"
  | "first-commit-reading"
  | "first-commit-committing";

const SIZE_CLASS: Record<DialogSize, string | undefined> = {
  default: undefined,
  wide: styles.wide,
  apply: styles.apply,
  diff: styles.diff,
  "first-commit": styles.firstCommit,
  "first-commit-reading": cx(styles.firstCommit, styles.reading),
  "first-commit-committing": cx(styles.firstCommit, styles.committing),
};

export interface DialogProps {
  open: boolean;
  title: string;
  /** Escape and a click on the backdrop call this. */
  onClose: () => void;
  /** Actions, right-aligned: the secondary one first, the primary or danger one last. */
  footer: ReactNode;
  /**
   * `wide` is for content that needs room, such as the full text of a log entry. `apply` is the
   * apply dialog's states without a code viewer, `diff` the code viewer's (the window's height too),
   * `first-commit` the first commit dialog, and its `-reading` and `-committing` the two waiting
   * states, which keep a height of their own so the dialog does not jump (DESIGN_SYSTEM.md, Dialogs).
   */
  size?: DialogSize;
  /** The element that gets focus on open; defaults to the first focusable element. */
  initialFocus?: RefObject<HTMLElement | null>;
  children: ReactNode;
}

const FOCUSABLE =
  'a[href], button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])';

/**
 * A modal dialog: focus moves in on open, is trapped while open and returns to the opener on
 * close; Escape and the backdrop close it; the rest of the page is inert. Hand-written instead
 * of the native element so it behaves the same in every WebView and in the test DOM.
 */
export function Dialog(props: DialogProps) {
  return props.open ? <DialogSurface {...props} /> : null;
}

function DialogSurface({ title, onClose, footer, size = "default", initialFocus, children }: DialogProps) {
  const titleId = useId();
  const panel = useRef<HTMLDivElement>(null);
  const scrim = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const opener = document.activeElement;
    // Everything else on the page stops receiving focus and clicks while the dialog is open.
    const silenced = [...document.body.children].filter(
      (element) => element !== scrim.current && !element.hasAttribute("inert"),
    );
    silenced.forEach((element) => {
      element.setAttribute("inert", "");
    });

    const first = panel.current?.querySelector<HTMLElement>(FOCUSABLE);
    (initialFocus?.current ?? first ?? panel.current)?.focus();

    return () => {
      silenced.forEach((element) => {
        element.removeAttribute("inert");
      });
      if (opener instanceof HTMLElement && opener.isConnected) {
        opener.focus();
      }
    };
    // Focus moves once, when the dialog opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  function onKeyDown(event: React.KeyboardEvent<HTMLDivElement>): void {
    if (event.key === "Escape") {
      event.stopPropagation();
      onClose();
      return;
    }
    if (event.key !== "Tab" || panel.current === null) {
      return;
    }
    const items = [...panel.current.querySelectorAll<HTMLElement>(FOCUSABLE)];
    const first = items[0];
    const last = items[items.length - 1];
    if (first === undefined || last === undefined) {
      event.preventDefault();
      return;
    }
    const active = document.activeElement;
    if (event.shiftKey && (active === first || active === panel.current)) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && active === last) {
      event.preventDefault();
      first.focus();
    }
  }

  // The scrim is a body child of its own (the portal), so the app root can be made inert beside it.
  return createPortal(
    <div
      ref={scrim}
      className={styles.scrim}
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) {
          onClose();
        }
      }}
    >
      <div
        ref={panel}
        className={cx(styles.dialog, SIZE_CLASS[size])}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        tabIndex={-1}
        onKeyDown={onKeyDown}
      >
        <h2 id={titleId} className={styles.title}>
          {title}
        </h2>
        <div className={styles.body}>{children}</div>
        <div className={styles.footer}>{footer}</div>
      </div>
    </div>,
    document.body,
  );
}
