import { useRef, type KeyboardEvent } from "react";

/** What each option of a radio group spreads on its element. */
export interface RadioItemProps {
  ref: (element: HTMLElement | null) => void;
  role: "radio";
  "aria-checked": boolean;
  tabIndex: number;
  onClick: () => void;
  onKeyDown: (event: KeyboardEvent) => void;
}

/**
 * The WAI-ARIA radio group keyboard model over `options`: one tab stop (the checked option, or the
 * first when none is), the arrows move to the previous or next option and select it (wrapping),
 * Home and End go to the ends, Space selects the focused one. Selection follows focus, so a choice
 * applies as the user moves. Returns the props of the option at `index`.
 */
export function useRovingRadio<T>(
  options: readonly T[],
  value: T,
  onChange: (value: T) => void,
): (option: T, index: number) => RadioItemProps {
  const elements = useRef<(HTMLElement | null)[]>([]);
  const checkedIndex = options.indexOf(value);

  const select = (index: number) => {
    const option = options[index];
    if (option === undefined) {
      return;
    }
    onChange(option);
    elements.current[index]?.focus();
  };

  return (option, index) => ({
    ref: (element) => {
      elements.current[index] = element;
    },
    role: "radio",
    "aria-checked": index === checkedIndex,
    tabIndex: index === checkedIndex || (checkedIndex === -1 && index === 0) ? 0 : -1,
    onClick: () => {
      onChange(option);
    },
    onKeyDown: (event) => {
      const last = options.length - 1;
      let target: number;
      switch (event.key) {
        case "ArrowRight":
        case "ArrowDown":
          target = index === last ? 0 : index + 1;
          break;
        case "ArrowLeft":
        case "ArrowUp":
          target = index === 0 ? last : index - 1;
          break;
        case "Home":
          target = 0;
          break;
        case "End":
          target = last;
          break;
        case " ":
          target = index;
          break;
        default:
          return;
      }
      event.preventDefault();
      select(target);
    },
  });
}
