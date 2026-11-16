import { Fragment } from "react";

/** A sentence from `messages.ts` whose backticked words are drawn as code. */
export function Marked({ text }: { text: string }) {
  return (
    <>
      {text.split("`").map((part, index) =>
        index % 2 === 1 ? (
          <span key={index} className="mono">
            {part}
          </span>
        ) : (
          <Fragment key={index}>{part}</Fragment>
        ),
      )}
    </>
  );
}
