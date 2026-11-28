import { useEffect, useRef } from "react";
import {
  closePage,
  panelTabs,
  tabPageId,
  type PanelUpdate,
  type SessionPanelState,
} from "./useSessionPanelState";

export type PanelShortcut =
  | { kind: "tab"; index: number }
  | { kind: "step"; by: -1 | 1 }
  | { kind: "close" }
  | { kind: "toggle" };

export function isMacPlatform(): boolean {
  if (typeof navigator === "undefined") return false;
  return /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
}

// The US-layout key, shifted or not, for an event that carries no physical key code.
const KEY_CODES: Record<string, string> = {
  ".": "Period",
  ">": "Period",
  "[": "BracketLeft",
  "{": "BracketLeft",
  "]": "BracketRight",
  "}": "BracketRight",
  w: "KeyW",
  W: "KeyW",
  ...Object.fromEntries(
    ["!", "@", "#", "$", "%", "^", "&", "*", "("].flatMap((shifted, i) => [
      [shifted, `Digit${i + 1}`],
      [String(i + 1), `Digit${i + 1}`],
    ]),
  ),
};

function codeFromKey(key: string | undefined): string {
  return (key && KEY_CODES[key]) || "";
}

/**
 * The session panel shortcut a key press makes: Control+Shift on macOS, Alt+Shift elsewhere,
 * read by the physical key so Shift and the layout do not change it (docs/features/spaces.md,
 * Workspace tabs). Command chords stay the browser's.
 */
export function panelShortcut(
  event: Pick<
    KeyboardEvent,
    "code" | "key" | "ctrlKey" | "altKey" | "shiftKey" | "metaKey"
  >,
  mac: boolean,
): PanelShortcut | null {
  if (!event.shiftKey || event.metaKey) return null;
  const chord = mac
    ? event.ctrlKey && !event.altKey
    : event.altKey && !event.ctrlKey;
  if (!chord) return null;
  const code = event.code || codeFromKey(event.key);
  const digit = /^Digit([1-9])$/.exec(code);
  if (digit) return { kind: "tab", index: Number(digit[1]) - 1 };
  if (code === "BracketLeft") return { kind: "step", by: -1 };
  if (code === "BracketRight") return { kind: "step", by: 1 };
  if (code === "KeyW") return { kind: "close" };
  if (code === "Period") return { kind: "toggle" };
  return null;
}

/** The panel change a shortcut makes, or null when it changes nothing. */
export function applyShortcut(
  state: SessionPanelState,
  shortcut: PanelShortcut,
): Partial<SessionPanelState> | null {
  const tabs = panelTabs(state);
  if (shortcut.kind === "tab")
    return shortcut.index < tabs.length ? { tab: tabs[shortcut.index] } : null;
  if (shortcut.kind === "step") {
    const at = Math.max(0, tabs.indexOf(state.tab));
    return { tab: tabs[(at + shortcut.by + tabs.length) % tabs.length] };
  }
  if (shortcut.kind === "close") {
    const pageId = tabPageId(state.tab);
    return pageId ? closePage(state, pageId) : null;
  }
  return null;
}

/** Listens for the panel shortcuts on the desktop layout; they wait while a dialog is open. */
export function usePanelShortcuts({
  enabled,
  state,
  update,
  open,
  setOpen,
}: {
  enabled: boolean;
  state: SessionPanelState;
  update: (change: PanelUpdate) => void;
  open: boolean;
  setOpen: (open: boolean) => void;
}) {
  const latest = useRef({ state, update, open, setOpen });
  useEffect(() => {
    latest.current = { state, update, open, setOpen };
  });

  useEffect(() => {
    if (!enabled) return;
    const mac = isMacPlatform();
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.repeat) return;
      const shortcut = panelShortcut(event, mac);
      if (!shortcut) return;
      if (document.querySelector('[role="dialog"], [role="alertdialog"]'))
        return;
      event.preventDefault();
      const { state, update, open, setOpen } = latest.current;
      if (shortcut.kind === "toggle") {
        setOpen(!open);
        return;
      }
      const change = applyShortcut(state, shortcut);
      if (!change) return;
      update(change);
      if (!open) setOpen(true);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [enabled]);
}
