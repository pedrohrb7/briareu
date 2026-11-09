import { useEffect, useId, useRef, useState, type KeyboardEvent, type ReactNode } from "react";

import { cx } from "./cx";
import styles from "./Menu.module.css";

export interface MenuItem {
  id: string;
  label: string;
  /** Unavailable right now: it stays in the menu, can be reached, and does nothing. */
  disabled?: boolean;
  /** Why it is unavailable, written beside the label (and part of its accessible name). */
  reason?: string;
  tone?: "default" | "danger";
  onSelect: () => void;
}

interface MenuIconProps {
  /** The accessible name of the button that opens the menu. */
  label: string;
  icon: ReactNode;
  items: readonly MenuItem[];
}

interface MenuLinkProps {
  /** The name of the menu itself; the button is named by its visible words. */
  label: string;
  /** The words of a link-styled button (the prototype's `.link`) that opens the menu below its start edge. */
  linkText: string;
  items: readonly MenuItem[];
}

type MenuProps = MenuIconProps | MenuLinkProps;

/**
 * An icon button that opens a small menu. The button carries `aria-haspopup` and `aria-expanded`;
 * the arrow keys move between the items, Escape and a click outside close it, and focus goes back
 * to the button.
 */
export function Menu(props: MenuProps) {
  const { label, items } = props;
  const link = "linkText" in props;
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const menuId = useId();

  useEffect(() => {
    if (!open) {
      return;
    }
    root.current?.querySelector<HTMLElement>('[role="menuitem"]')?.focus();
    function onPointerDown(event: MouseEvent): void {
      if (event.target instanceof Node && !root.current?.contains(event.target)) {
        setOpen(false);
      }
    }
    document.addEventListener("mousedown", onPointerDown);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
    };
  }, [open]);

  function close(): void {
    setOpen(false);
    button.current?.focus();
  }

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>): void {
    if (event.key === "Escape" && open) {
      event.stopPropagation();
      close();
      return;
    }
    if (!open || (event.key !== "ArrowDown" && event.key !== "ArrowUp")) {
      return;
    }
    event.preventDefault();
    const entries = [...(root.current?.querySelectorAll<HTMLElement>('[role="menuitem"]') ?? [])];
    const at = entries.indexOf(document.activeElement as HTMLElement);
    const step = event.key === "ArrowDown" ? 1 : -1;
    entries[(at + step + entries.length) % entries.length]?.focus();
  }

  return (
    <div ref={root} className={styles.root} onKeyDown={onKeyDown}>
      <button
        ref={button}
        type="button"
        className={link ? styles.linkTrigger : styles.trigger}
        {...(link ? {} : { "aria-label": label, title: label })}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? menuId : undefined}
        onClick={() => {
          setOpen(!open);
        }}
      >
        {link ? props.linkText : props.icon}
      </button>
      {open ? (
        <div id={menuId} role="menu" aria-label={label} className={cx(styles.menu, link && styles.fromStart)}>
          {items.map((item) => (
            <button
              key={item.id}
              type="button"
              role="menuitem"
              className={cx(styles.item, item.tone === "danger" && styles.danger)}
              aria-disabled={item.disabled === true ? true : undefined}
              onClick={() => {
                if (item.disabled === true) {
                  return;
                }
                setOpen(false);
                // Focus stays on the button, so the keyboard does not start over from the page's top.
                button.current?.focus();
                item.onSelect();
              }}
            >
              {item.label}
              {item.reason === undefined ? null : (
                <>
                  {" "}
                  <span className={styles.reason}>{item.reason}</span>
                </>
              )}
            </button>
          ))}
        </div>
      ) : null}
    </div>
  );
}
