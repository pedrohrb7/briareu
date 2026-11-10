/**
 * Moves focus to an item of the Needs you inbox (the inspector's "Answer above"): the answer box of
 * an open question, else the item's action when that can take focus, else the row itself; when the
 * inbox is collapsed beside the inspector and the item is not drawn, the first action there.
 * Returns whether anything took focus.
 */
export function focusNeedsItem(key: string): boolean {
  const inbox = document.querySelector<HTMLElement>("[data-needs-key]")?.parentElement;
  if (inbox === null || inbox === undefined) {
    return false;
  }
  const rows = [...inbox.querySelectorAll<HTMLElement>("[data-needs-key]")];
  const row = rows.find((candidate) => candidate.dataset["needsKey"] === key) ?? rows[0];
  const field = row?.querySelector<HTMLElement>("[data-needs-focus]");
  const action = row?.querySelector<HTMLButtonElement>("button:not(:disabled)");
  const target = field ?? action ?? row;
  target?.focus();
  return target !== undefined && document.activeElement === target;
}
