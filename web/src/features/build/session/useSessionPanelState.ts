import { useCallback, useState } from "react";

/** The session panel's four fixed tabs, in order (docs/features/spaces.md, Workspace tabs). */
export const FIXED_TABS = [
  "overview",
  "changes",
  "files",
  "processes",
] as const;
export type FixedTab = (typeof FIXED_TABS)[number];
/** A fixed tab, or `page:<id>` for an Office page opened from the feed. */
export type PanelTab = FixedTab | `page:${string}`;

export interface SessionPanelState {
  tab: PanelTab;
  filesMode: "all" | "docs";
  filePath?: string;
  /** Markdown shows rendered unless the operator switched to its source. */
  markdownSource: boolean;
  diffPath?: string;
  processId?: string;
  /** Office pages opened as tabs, in the order opened. */
  pages: string[];
}

const DEFAULT_STATE: SessionPanelState = {
  tab: "overview",
  filesMode: "all",
  markdownSource: false,
  pages: [],
};

const KEY_PREFIX = "rushdino.build.panel.";

export function pageTab(pageId: string): PanelTab {
  return `page:${pageId}`;
}

export function tabPageId(tab: PanelTab): string | null {
  return tab.startsWith("page:") ? tab.slice(5) : null;
}

/** Every tab in strip order: the fixed four, then the pages. */
export function panelTabs(state: SessionPanelState): PanelTab[] {
  return [...FIXED_TABS, ...state.pages.map(pageTab)];
}

/** A stored state, checked field by field so an old or edited value cannot break the panel. */
export function readPanelState(raw: string | null): SessionPanelState {
  if (!raw) return DEFAULT_STATE;
  let value: unknown;
  try {
    value = JSON.parse(raw);
  } catch {
    return DEFAULT_STATE;
  }
  if (!value || typeof value !== "object") return DEFAULT_STATE;
  const v = value as Record<string, unknown>;
  const text = (x: unknown) => (typeof x === "string" && x ? x : undefined);
  const pages = Array.isArray(v.pages)
    ? [
        ...new Set(
          v.pages.filter((p): p is string => typeof p === "string" && p !== ""),
        ),
      ]
    : [];
  const state: SessionPanelState = {
    tab: "overview",
    filesMode: v.filesMode === "docs" ? "docs" : "all",
    filePath: text(v.filePath),
    markdownSource: v.markdownSource === true,
    diffPath: text(v.diffPath),
    processId: text(v.processId),
    pages,
  };
  const tab = text(v.tab) as PanelTab | undefined;
  if (tab && panelTabs(state).includes(tab)) state.tab = tab;
  return state;
}

function load(sessionId: string): SessionPanelState {
  try {
    return readPanelState(window.localStorage.getItem(KEY_PREFIX + sessionId));
  } catch {
    return DEFAULT_STATE;
  }
}

function save(sessionId: string, state: SessionPanelState) {
  try {
    window.localStorage.setItem(KEY_PREFIX + sessionId, JSON.stringify(state));
  } catch {
    // A private window or blocked storage only forgets the panel.
  }
}

export type PanelUpdate =
  | Partial<SessionPanelState>
  | ((state: SessionPanelState) => Partial<SessionPanelState>);

/** Closes a page tab; the tab to its left becomes active when it was the active one. */
export function closePage(
  state: SessionPanelState,
  pageId: string,
): Partial<SessionPanelState> {
  const tabs = panelTabs(state);
  const at = tabs.indexOf(pageTab(pageId));
  if (at < 0) return {};
  const pages = state.pages.filter((p) => p !== pageId);
  return state.tab === pageTab(pageId)
    ? { pages, tab: tabs[at - 1] }
    : { pages };
}

/** Opens or switches to an Office page's tab. */
export function openPage(
  state: SessionPanelState,
  pageId: string,
): Partial<SessionPanelState> {
  return {
    pages: state.pages.includes(pageId)
      ? state.pages
      : [...state.pages, pageId],
    tab: pageTab(pageId),
  };
}

/** The open session's panel state, kept per session in this browser. */
export function useSessionPanelState(sessionId: string | undefined) {
  const [states, setStates] = useState<Record<string, SessionPanelState>>({});
  const state = sessionId
    ? (states[sessionId] ?? load(sessionId))
    : DEFAULT_STATE;

  const update = useCallback(
    (change: PanelUpdate) => {
      if (!sessionId) return;
      setStates((prev) => {
        const current = prev[sessionId] ?? load(sessionId);
        const next = {
          ...current,
          ...(typeof change === "function" ? change(current) : change),
        };
        save(sessionId, next);
        return { ...prev, [sessionId]: next };
      });
    },
    [sessionId],
  );

  return [state, update] as const;
}
