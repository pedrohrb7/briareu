import { useId } from "react";

import type { PermissionDenial } from "../../bindings/PermissionDenial";
import { formatNumber } from "../../lib/format";
import { cx } from "../../ui/cx";
import { Dot } from "../../ui/Dot";
import styles from "./DenialsList.module.css";
import { DENIALS_HELP, DENIALS_TITLE } from "./messages";

/** Rule 20: what the permission rules denied, so the user can add it to the allowlist of a next run. */
export function DenialsList({ denials }: { denials: readonly PermissionDenial[] }) {
  const titleId = useId();
  if (denials.length === 0) {
    return null;
  }
  return (
    <section className={styles.denials} aria-labelledby={titleId}>
      <h3 id={titleId} className={styles.title}>
        <Dot kind="warning" />
        {DENIALS_TITLE}
        <span className={cx(styles.count, "tabular")}>{formatNumber(denials.length)}</span>
      </h3>
      <ul className={styles.list}>
        {denials.map((denial, index) => (
          // A denial has no id of its own (the call id can be missing), so its place in the list is its key.
          <li key={`${String(index)}-${denial.call_id ?? ""}`} className={styles.item}>
            <span className={styles.tool}>{denial.tool}</span>
            <code className={styles.summary}>{denial.summary}</code>
          </li>
        ))}
      </ul>
      <p className={styles.help}>{DENIALS_HELP}</p>
    </section>
  );
}
