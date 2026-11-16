import { useId } from "react";

import type { FlaggedEntry } from "../../bindings/FlaggedEntry";
import { visibleText } from "../diff/diffModel";
import { cx } from "../../ui/cx";
import { Dot } from "../../ui/Dot";
import styles from "./FlaggedGroup.module.css";
import * as t from "./messages";

interface FlaggedGroupProps {
  flagged: readonly FlaggedEntry[];
  /** Warnings the core cut beyond its limit. */
  omitted: number;
}

/**
 * "Check these first" (rule 71): what may hold a secret, build or dependency output, a very large
 * file and a very large commit, always expanded above the tree. Advice only: nothing leaves the commit.
 */
export function FlaggedGroup({ flagged, omitted }: FlaggedGroupProps) {
  const headingId = useId();
  return (
    <section className={styles.group} aria-labelledby={headingId}>
      <h3 className={styles.head}>
        <Dot kind="warning" />
        <span id={headingId}>{t.FLAGGED_TITLE}</span>
      </h3>
      <ul className={styles.items}>
        {flagged.map((item, index) =>
          item.kind === "large_commit" ? (
            <li key={`commit-${String(index)}`} className={styles.item}>
              <span className={styles.line}>{t.largeCommit(item.bytes)}</span>
            </li>
          ) : (
            <li key={`${item.kind}-${item.path ?? ""}`} className={styles.item}>
              <span className={cx(styles.name, "mono")} title={visibleText(item.path ?? "")}>
                {visibleText(item.path ?? "")}
                {item.kind === "build_output" ? "/" : ""}
              </span>
              <span className={styles.size}>{t.flaggedSize(item.files, item.bytes, item.kind)}</span>
              <span className={styles.why}>{t.flaggedWhy(item.kind)}</span>
            </li>
          ),
        )}
        {omitted > 0 ? (
          <li className={styles.item}>
            <span className={styles.why}>{t.flaggedMore(omitted)}</span>
          </li>
        ) : null}
      </ul>
    </section>
  );
}
