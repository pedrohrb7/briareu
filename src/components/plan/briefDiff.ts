// A word-level comparison of an old brief and a new one, for highlighting what the new one adds.

export interface BriefSegment {
  text: string;
  /** The words are new (or changed) in the new brief. */
  added: boolean;
}

/** Past this many table cells the middle of a long text is marked whole instead of compared. */
const MAX_CELLS = 2_000_000;

/** Words and the spaces between them, so that joining the pieces gives the text back. */
const isSpace = (text: string): boolean => /^\s+$/.test(text);

const tokens = (text: string): string[] => text.split(/(\s+)/).filter((part) => part !== "");

/**
 * The new brief in pieces, each marked when it is not in the old one. Only the new text is
 * returned: words that were removed are not shown. The common start and end are found first, then
 * the words in between are matched by their longest common subsequence.
 */
export function briefSegments(before: string, after: string): BriefSegment[] {
  const a = tokens(before);
  const b = tokens(after);
  let start = 0;
  while (start < a.length && start < b.length && a[start] === b[start]) {
    start += 1;
  }
  let endA = a.length;
  let endB = b.length;
  while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) {
    endA -= 1;
    endB -= 1;
  }
  const middleA = a.slice(start, endA);
  const middleB = b.slice(start, endB);
  const marks = matched(middleA, middleB);

  const pieces: BriefSegment[] = [
    ...b.slice(0, start).map((text) => ({ text, added: false })),
    ...middleB.map((text, index) => ({ text, added: !isSpace(text) && !(marks[index] ?? false) })),
    ...b.slice(endB).map((text) => ({ text, added: false })),
  ];
  // Spaces between two added words are added too, so that the highlight is one run.
  const filled = pieces.map((piece, index) => {
    const previous = pieces[index - 1];
    const next = pieces[index + 1];
    return isSpace(piece.text) && previous?.added === true && next?.added === true ? { ...piece, added: true } : piece;
  });
  const merged: BriefSegment[] = [];
  for (const piece of filled) {
    const last = merged.at(-1);
    if (last?.added === piece.added) {
      last.text += piece.text;
    } else {
      merged.push({ ...piece });
    }
  }
  return merged;
}

/** For each token of `b`, whether it is part of the longest common subsequence with `a`. */
function matched(a: readonly string[], b: readonly string[]): boolean[] {
  if (a.length === 0 || b.length === 0) {
    return b.map(() => false);
  }
  if (a.length * b.length > MAX_CELLS) {
    return b.map(() => false);
  }
  const width = b.length + 1;
  const table = new Uint32Array((a.length + 1) * width);
  for (let i = a.length - 1; i >= 0; i -= 1) {
    for (let j = b.length - 1; j >= 0; j -= 1) {
      table[i * width + j] =
        a[i] === b[j] ? (table[(i + 1) * width + j + 1] ?? 0) + 1 : Math.max(table[(i + 1) * width + j] ?? 0, table[i * width + j + 1] ?? 0);
    }
  }
  const marks = b.map(() => false);
  let i = 0;
  let j = 0;
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) {
      marks[j] = true;
      i += 1;
      j += 1;
    } else if ((table[(i + 1) * width + j] ?? 0) >= (table[i * width + j + 1] ?? 0)) {
      i += 1;
    } else {
      j += 1;
    }
  }
  return marks;
}
