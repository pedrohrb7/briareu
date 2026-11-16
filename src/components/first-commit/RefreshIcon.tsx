import type { SVGProps } from "react";

/** The circular arrow of Refresh; decorative, it sits beside the word. */
export function RefreshIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <svg
      viewBox="0 0 16 16"
      width="16"
      height="16"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
      {...props}
    >
      <path d="M13 3.5v3h-3" />
      <path d="M12.6 6.5A5 5 0 1 0 13 8.5" />
    </svg>
  );
}
