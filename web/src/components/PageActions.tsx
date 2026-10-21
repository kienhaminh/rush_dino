import { useContext, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { PageActionsSlot } from "./pageActionsSlot";

/**
 * A page's actions, shown at the right of the workspace title bar like the
 * mock's page header; rendered in place when there is no title bar. Use
 * `at="controls"` for an icon control that belongs beside the workspace
 * controls, such as a panel toggle.
 */
export function PageActions({
  at = "actions",
  children,
}: {
  at?: "actions" | "controls";
  children: ReactNode;
}) {
  const slot = useContext(PageActionsSlot)?.[at];
  return slot ? createPortal(children, slot) : <>{children}</>;
}
