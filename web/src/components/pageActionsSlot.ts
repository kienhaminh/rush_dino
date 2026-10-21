import { createContext } from "react";

/** Where a page's own actions go in the workspace title bar. */
export const PageActionsSlot = createContext<HTMLElement | null>(null);
