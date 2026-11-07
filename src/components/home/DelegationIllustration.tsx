interface DelegationIllustrationProps {
  className?: string;
}

/** A leader node delegating to three workers: the product's core idea, as a decorative mark. */
export function DelegationIllustration({ className }: DelegationIllustrationProps) {
  return (
    <svg
      className={className}
      viewBox="4 4 104 60"
      fill="none"
      aria-hidden="true"
      focusable="false"
    >
      <g stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
        <path d="M56 22v12M56 34H20v12M56 34h36v12M56 34v12" />
      </g>
      <rect
        x="40"
        y="6"
        width="32"
        height="16"
        rx="4"
        fill="var(--color-accent)"
      />
      <g stroke="currentColor" strokeWidth="1.5">
        <rect x="6" y="46" width="28" height="16" rx="4" />
        <rect x="42" y="46" width="28" height="16" rx="4" />
        <rect x="78" y="46" width="28" height="16" rx="4" />
      </g>
    </svg>
  );
}
