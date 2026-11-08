import type { ReactNode } from "react";

import { cx } from "./cx";
import { AlertIcon, InfoIcon } from "./icons";
import styles from "./Notice.module.css";

export type NoticeTone = "info" | "warning" | "danger";

interface NoticeProps {
  tone: NoticeTone;
  /** Shown bold on the first line; the children are the explanation. */
  title?: string;
  /** `alert` for something that just went wrong, `status` for a quiet update; none for static text. */
  role?: "alert" | "status";
  children?: ReactNode;
}

/** An inline banner: icon, words and a tone, never color alone (DESIGN_SYSTEM.md, error states). */
export function Notice({ tone, title, role, children }: NoticeProps) {
  return (
    <div className={cx(styles.notice, styles[tone])} role={role}>
      {tone === "info" ? <InfoIcon /> : <AlertIcon />}
      <div className={styles.content}>
        {title === undefined ? null : <p className={styles.title}>{title}</p>}
        {children}
      </div>
    </div>
  );
}
