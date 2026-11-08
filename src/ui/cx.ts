/** Joins class names, skipping the ones that are not set (CSS module lookups are `string | undefined`). */
export function cx(...names: (string | false | null | undefined)[]): string {
  return names.filter(Boolean).join(" ");
}
