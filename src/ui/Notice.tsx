import type { ReactNode } from "react";

import { Dot } from "./Dot";
import { cx } from "./cx";
import styles from "./Notice.module.css";

export type NoticeTone = "info" | "success" | "warning" | "danger";

interface NoticeProps {
  tone: NoticeTone;
  /** Shown first, in medium weight; the children are the explanation. */
  title?: string;
  /** `alert` for something that just went wrong, `status` for a quiet update; none for static text. */
  role?: "alert" | "status";
  className?: string;
  children?: ReactNode;
}

/** A callout: a dot in the tone's color, words and an explanation (DESIGN_SYSTEM.md, Inbox and callouts). */
export function Notice({ tone, title, role, className, children }: NoticeProps) {
  return (
    <div className={cx(styles.notice, className)} role={role}>
      <Dot kind={tone} className={styles.dot} />
      <div className={styles.content}>
        {title === undefined ? null : <p className={styles.title}>{title}</p>}
        {children}
      </div>
    </div>
  );
}
