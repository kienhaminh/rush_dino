import type { SVGProps } from "react";

// The shared 16px icon vocabulary from the RushDino Mock design (Claude Design).
const icons = {
  workflows: (
    <g>
      <path d="M8 13.5V8.6M8 8.6 4 3.4M8 8.6l4-5.2" />
      <path d="M3.2 5.6 4 3.4l2.2.5M12.8 5.6 12 3.4l-2.2.5" />
    </g>
  ),
  projectRefresh: (
    <g>
      <path d="M12.6 8.5A4.6 4.6 0 1 1 8 3.9" />
      <path d="M7 1.9 9.2 3.9 7 5.9" />
    </g>
  ),
  projectSettings: (
    <g>
      <path d="M1.8 4.2h6.9M11.3 4.2h2.9M1.8 8h2.9M7.3 8h6.9M1.8 11.8h6.9M11.3 11.8h2.9" />
      <circle cx="10" cy="4.2" r="1.3" />
      <circle cx="6" cy="8" r="1.3" />
      <circle cx="10" cy="11.8" r="1.3" />
    </g>
  ),
  chat: (
    <path d="M3 4.5A1.5 1.5 0 0 1 4.5 3h7A1.5 1.5 0 0 1 13 4.5v5a1.5 1.5 0 0 1-1.5 1.5H7.2L4.2 13.4V11A1.5 1.5 0 0 1 3 9.5z" />
  ),
  home: (
    <path d="M2.5 7.3 8 2.8l5.5 4.5M4 6.1v6.4a.5.5 0 0 0 .5.5h2.3V9.6h2.4V13h2.3a.5.5 0 0 0 .5-.5V6.1" />
  ),
  power: <path d="M8 2.5v5M4.6 4.6a5 5 0 1 0 6.8 0" />,
  refresh: (
    <path d="M13 8a5 5 0 0 0-8.6-3.4L3 6M3 2.8V6h3.2M3 8a5 5 0 0 0 8.6 3.4L13 10M13 13.2V10H9.8" />
  ),
  trace: <path d="M3 4h5M6 8h6M9 12h4" />,
  search: (
    <g>
      <circle cx="7" cy="7" r="4.5" />
      <path d="m10.5 10.5 3 3" />
    </g>
  ),
  side: (
    <g>
      <rect x="2" y="3" width="12" height="10" rx="2" />
      <path d="M6 3v10" />
    </g>
  ),
  panelR: (
    <g>
      <rect x="1" y="2.6" width="14" height="10.8" rx="2.2" />
      <path d="M10.2 2.6v10.8M11.6 6.4h1.6M11.6 9.6h1.6" />
    </g>
  ),
  list: (
    <g>
      <rect x="2" y="3" width="12" height="10" rx="2" />
      <path d="M4.5 5.5h7M4.5 8h7M4.5 10.5h4" />
    </g>
  ),
  folder: (
    <g>
      <path d="M2 4.5A1.5 1.5 0 0 1 3.5 3H6l1.5 1.5h5A1.5 1.5 0 0 1 14 6v5.5a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 11.5z" />
    </g>
  ),
  agents: (
    <g>
      <circle cx="6" cy="6" r="2.2" />
      <path d="M2 13c.4-2.3 2-3.5 4-3.5s3.6 1.2 4 3.5" />
      <circle cx="11.5" cy="6.5" r="1.7" />
      <path d="M11.5 9.8c1.5 0 2.5.9 2.8 2.6" />
    </g>
  ),
  plus: (
    <g>
      <path d="M8 2v12M2 8h12" />
    </g>
  ),
  metrics: (
    <g>
      <rect x="2.5" y="8" width="3" height="5.5" rx="1" />
      <rect x="6.5" y="4" width="3" height="9.5" rx="1" />
      <rect x="10.5" y="6.5" width="3" height="7" rx="1" />
    </g>
  ),
  settings: (
    <g>
      <path d="M2.5 4H5M8 4h5.5M2.5 8H5.5M8.5 8h5M2.5 12h1.2M6.5 12h7" />
      <circle cx="6.5" cy="4" r="1.4" />
      <circle cx="7" cy="8" r="1.4" />
      <circle cx="5" cy="12" r="1.4" />
    </g>
  ),
  chip: (
    <g>
      <rect x="3.5" y="3.5" width="9" height="9" rx="1.8" />
      <rect x="6.2" y="6.2" width="3.6" height="3.6" rx=".8" />
      <path d="M6.5 1.5v2M9.5 1.5v2M6.5 12.5v2M9.5 12.5v2M1.5 6.5h2M1.5 9.5h2M12.5 6.5h2M12.5 9.5h2" />
    </g>
  ),
  term: (
    <g>
      <rect x="2" y="3" width="12" height="10" rx="2" />
      <path d="m5.5 6.5 2 1.5-2 1.5M9 10h2.5" />
    </g>
  ),
  pen: (
    <g>
      <path d="m3 13 .6-3L11 2.6a1.4 1.4 0 0 1 2 2L5.6 12z" />
    </g>
  ),
  studio: (
    <g>
      <rect x="2.5" y="3" width="11" height="10" rx="2" />
      <path d="M2.5 6h11M5.5 9.5h2.5" />
    </g>
  ),
  learning: (
    <g>
      <path d="M7 2.5 8.2 6 11.5 7.2 8.2 8.4 7 12 5.8 8.4 2.5 7.2 5.8 6z" />
      <path d="M12 2v3M10.5 3.5h3" />
    </g>
  ),
  clock: (
    <g>
      <circle cx="8" cy="8" r="5.5" />
      <path d="M8 5v3l2 1.5" />
    </g>
  ),
  brain: (
    <g>
      <path d="M8 3.2v9.6M8 3.2a2.2 2.2 0 0 0-4 1.3 2.3 2.3 0 0 0-1 4 2.2 2.2 0 0 0 2 3.3A1.8 1.8 0 0 0 8 12.8M8 3.2a2.2 2.2 0 0 1 4 1.3 2.3 2.3 0 0 1 1 4 2.2 2.2 0 0 1-2 3.3 1.8 1.8 0 0 1-3 1" />
    </g>
  ),
  up: <path d="M8 13V3.5M4 7l4-3.5L12 7" />,
  stop: <rect x="4" y="4" width="8" height="8" rx="1.5" />,
  chevD: (
    <g>
      <path d="m4.5 6.5 3.5 3.5 3.5-3.5" />
    </g>
  ),
  close: <path d="m4 4 8 8M12 4l-8 8" />,
  back: <path d="M13 8H3m4-4L3 8l4 4" />,
  mic: (
    <g>
      <rect x="6" y="2" width="4" height="7.5" rx="2" />
      <path d="M3.8 7.8a4.2 4.2 0 0 0 8.4 0M8 12v2M5.6 14.2h4.8" />
    </g>
  ),
  experiment: (
    <g>
      <path d="M6.5 2.5h3M7 2.5v4L3.5 12.3a1 1 0 0 0 .9 1.5h7.2a1 1 0 0 0 .9-1.5L9 6.5v-4" />
      <path d="M5 10h6" />
    </g>
  ),
};

export type QuietIconName = keyof typeof icons;

export function QuietIcon({
  name,
  size = 16,
  ...props
}: {
  name: QuietIconName;
  size?: number;
} & Omit<SVGProps<SVGSVGElement>, "name">) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.4}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      {...props}
    >
      {icons[name]}
    </svg>
  );
}
