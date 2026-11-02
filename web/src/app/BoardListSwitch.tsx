import { Columns2, Menu } from "lucide-react";
import { PageActions } from "@/components/PageActions";
import { HeaderViewSwitch } from "./HeaderViewSwitch";

export type BoardListView = "board" | "list";

const views = [
  {
    value: "board",
    label: "Board",
    icon: <Columns2 size={12} aria-hidden="true" />,
  },
  {
    value: "list",
    label: "List",
    icon: <Menu size={12} aria-hidden="true" />,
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
