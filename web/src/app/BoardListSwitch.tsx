import { PageActions } from "@/components/PageActions";
import { HeaderViewSwitch } from "./HeaderViewSwitch";

export type BoardListView = "board" | "list";

const line = {
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.2,
  strokeLinecap: "round",
  strokeLinejoin: "round",
} as const;

const views = [
  {
    value: "board",
    label: "Board",
    icon: (
      <svg width="13" height="13" viewBox="0 0 14 14" aria-hidden="true">
        <rect x="1.8" y="2.2" width="3.2" height="9.6" rx="1" {...line} />
        <rect x="8.9" y="2.2" width="3.2" height="6.4" rx="1" {...line} />
      </svg>
    ),
  },
  {
    value: "list",
    label: "List",
    icon: (
      <svg width="13" height="13" viewBox="0 0 14 14" aria-hidden="true">
        <path d="M2.2 3.6h9.6M2.2 7h9.6M2.2 10.4h9.6" {...line} />
      </svg>
    ),
  },
] as const;

/**
 * Board and List for a page that offers both layouts. It places itself in
 * the title bar, so a page that needs it only renders it.
 */
export function BoardListSwitch({
  value,
  onChange,
}: {
  value: BoardListView;
  onChange: (value: BoardListView) => void;
}) {
  return (
    <PageActions>
      <HeaderViewSwitch
        label="Layout"
        value={value}
        options={views}
        onChange={onChange}
      />
    </PageActions>
  );
}
