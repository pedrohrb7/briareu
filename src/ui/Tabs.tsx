import { useId, useRef, type KeyboardEvent, type ReactNode } from "react";

import { cx } from "./cx";
import styles from "./Tabs.module.css";

export interface TabItem<Id extends string> {
  id: Id;
  label: string;
  /** A count or short note next to the label, tabular. */
  badge?: ReactNode;
}

interface TabsProps<Id extends string> {
  /** Names the tab list for assistive technology. */
  label: string;
  tabs: readonly TabItem<Id>[];
  value: Id;
  onValueChange: (id: Id) => void;
  /** The content of the selected tab. */
  children: ReactNode;
  className?: string;
}

/**
 * The ARIA tabs pattern (DESIGN_SYSTEM.md, Tabs): roving tabindex, Left/Right/Home/End move and
 * activate, the panel is labelled by its tab. The bar is sticky, the panel fills what is left.
 */
export function Tabs<Id extends string>({ label, tabs, value, onValueChange, children, className }: TabsProps<Id>) {
  const base = useId();
  const refs = useRef(new Map<Id, HTMLButtonElement>());
  const tabId = (id: Id): string => `${base}-tab-${id}`;
  const panelId = (id: Id): string => `${base}-panel-${id}`;

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>): void {
    const index = tabs.findIndex((tab) => tab.id === value);
    let next: number;
    switch (event.key) {
      case "ArrowRight":
        next = (index + 1) % tabs.length;
        break;
      case "ArrowLeft":
        next = (index - 1 + tabs.length) % tabs.length;
        break;
      case "Home":
        next = 0;
        break;
      case "End":
        next = tabs.length - 1;
        break;
      default:
        return;
    }
    event.preventDefault();
    const target = tabs[next];
    if (target !== undefined) {
      onValueChange(target.id);
      refs.current.get(target.id)?.focus();
    }
  }

  return (
    <div className={cx(styles.tabs, className)}>
      <div className={styles.list} role="tablist" aria-label={label} onKeyDown={onKeyDown}>
        {tabs.map((tab) => {
          const selected = tab.id === value;
          return (
            <button
              key={tab.id}
              ref={(element) => {
                if (element === null) {
                  refs.current.delete(tab.id);
                } else {
                  refs.current.set(tab.id, element);
                }
              }}
              id={tabId(tab.id)}
              type="button"
              role="tab"
              className={cx(styles.tab, selected && styles.selected)}
              aria-selected={selected}
              aria-controls={panelId(tab.id)}
              tabIndex={selected ? 0 : -1}
              onClick={() => {
                onValueChange(tab.id);
              }}
            >
              {tab.label}
              {tab.badge === undefined ? null : (
                <>
                  {/* The space keeps the accessible name readable: "Changed files 3". */}{" "}
                  <span className={cx(styles.badge, "tabular")}>{tab.badge}</span>
                </>
              )}
            </button>
          );
        })}
      </div>
      <div id={panelId(value)} className={styles.panel} role="tabpanel" aria-labelledby={tabId(value)}>
        {children}
      </div>
    </div>
  );
}
