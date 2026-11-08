import type { ButtonHTMLAttributes } from "react";

import { cx } from "./cx";
import styles from "./LinkButton.module.css";

/** A button drawn as accent text (the prototype's `.link`), for "+ Add" next to a list. */
export function LinkButton({ className, type = "button", ...rest }: ButtonHTMLAttributes<HTMLButtonElement>) {
  return <button {...rest} type={type} className={cx(styles.link, className)} />;
}
