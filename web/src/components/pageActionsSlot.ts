import { createContext } from "react";

/**
 * Where a page's own pieces go in the workspace title bar: `leading` sits
 * right after the page title (view tabs), `actions` sits left of the
 * workspace controls, `controls` joins them at the far right.
 */
export const PageActionsSlot = createContext<{
  leading?: HTMLElement | null;
  actions: HTMLElement | null;
  controls: HTMLElement | null;
} | null>(null);
