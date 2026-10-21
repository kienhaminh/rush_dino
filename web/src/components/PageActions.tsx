import { useContext, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { PageActionsSlot } from "./pageActionsSlot";

/**
 * A page's actions, shown at the right of the workspace title bar like the
 * mock's page header; rendered in place when there is no title bar.
 */
export function PageActions({ children }: { children: ReactNode }) {
  const slot = useContext(PageActionsSlot);
  return slot ? createPortal(children, slot) : <>{children}</>;
}
