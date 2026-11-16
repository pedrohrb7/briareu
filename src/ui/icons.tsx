import type { SVGProps } from "react";

// Small 16px line icons for the UI. Decorative: they always sit next to a text label or inside a
// button that has an accessible name, so they are hidden from assistive technology.

function Svg({ children, ...props }: SVGProps<SVGSVGElement>) {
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
      {children}
    </svg>
  );
}

export function PlusIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg {...props}>
      <path d="M8 3.5v9M3.5 8h9" />
    </Svg>
  );
}

export function CloseIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg {...props}>
      <path d="M4 4l8 8M12 4l-8 8" />
    </Svg>
  );
}

export function ArrowUpIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg {...props}>
      <path d="M8 13V3.5M4 7l4-4 4 4" />
    </Svg>
  );
}

export function ArrowDownIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg {...props}>
      <path d="M8 3v9.5M4 9l4 4 4-4" />
    </Svg>
  );
}

/** Settings: a gear, eight short teeth around a ring with a hub (theme plan rule 21). */
export function SettingsIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg {...props}>
      <circle cx="8" cy="8" r="4.75" />
      <circle cx="8" cy="8" r="1.75" />
      <path d="M8 1.5v1.75M8 12.75v1.75M1.5 8h1.75M12.75 8h1.75M3.4 3.4l1.24 1.24M11.36 11.36l1.24 1.24M3.4 12.6l1.24-1.24M11.36 4.64l1.24-1.24" />
    </Svg>
  );
}

/** Error and warning marker: a circle with an exclamation mark. */
export function AlertIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg {...props}>
      <circle cx="8" cy="8" r="6" />
      <path d="M8 4.75v3.75M8 11h.01" />
    </Svg>
  );
}

export function CheckIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg {...props}>
      <path d="M3.5 8.5l3 3 6-7" />
    </Svg>
  );
}

export function InfoIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg {...props}>
      <circle cx="8" cy="8" r="6" />
      <path d="M8 7.25V11M8 5h.01" />
    </Svg>
  );
}

export function CopyIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg {...props}>
      <rect x="5.5" y="5.5" width="7" height="7.5" rx="1.25" />
      <path d="M10.5 3.75V3.5a1 1 0 0 0-1-1h-5a1 1 0 0 0-1 1v6.5a1 1 0 0 0 1 1h.25" />
    </Svg>
  );
}

export function ChevronDownIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg {...props}>
      <path d="M4 6l4 4 4-4" />
    </Svg>
  );
}

/** Stop: a filled rounded square, for ending a running worker. */
export function StopIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg {...props} fill="currentColor" stroke="none">
      <rect x="4" y="4" width="8" height="8" rx="1.5" />
    </Svg>
  );
}

export function HomeIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg {...props}>
      <path d="M2.5 7.3L8 2.7l5.5 4.6V12.5a1 1 0 0 1-1 1h-9a1 1 0 0 1-1-1z" />
      <path d="M6.5 13.5V9.5h3v4" />
    </Svg>
  );
}

/** Move up, as the prototype draws it. */
export function MoveUpIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg {...props}>
      <path d="M4 9.5L8 5.5l4 4" />
    </Svg>
  );
}

/** Move down, as the prototype draws it. */
export function MoveDownIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg {...props}>
      <path d="M4 6.5l4 4 4-4" />
    </Svg>
  );
}

export function TrashIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg strokeWidth="1.4" {...props}>
      <path d="M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.5 8.5h6l.5-8.5" />
    </Svg>
  );
}

/** A pulse line: the leader's activity. */
export function ActivityIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg {...props}>
      <path d="M1.5 8h3l2-5 3 10 2-5h3" />
    </Svg>
  );
}

/** Send, as the prototype's composer draws it. */
export function SendIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg {...props}>
      <path d="M8 13V3M3.5 7.5L8 3l4.5 4.5" />
    </Svg>
  );
}

export function MoreIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg fill="currentColor" stroke="none" {...props}>
      <circle cx="3.5" cy="8" r="1.2" />
      <circle cx="8" cy="8" r="1.2" />
      <circle cx="12.5" cy="8" r="1.2" />
    </Svg>
  );
}

/** A pencil, as the prototype's Edit button draws it. */
export function PencilIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg strokeWidth="1.4" {...props}>
      <path d="M10.5 2.5l3 3L6 13H3v-3z" />
    </Svg>
  );
}

/** A folder, as the prototype draws Open folder. */
export function FolderIcon(props: SVGProps<SVGSVGElement>) {
  return (
    <Svg {...props}>
      <path d="M1.5 4.5a1 1 0 0 1 1-1h3l1.5 1.5h6a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1h-10a1 1 0 0 1-1-1z" />
    </Svg>
  );
}
