import { useSyncExternalStore } from "react";

/**
 * Developer mode is a per-browser display setting, off by default. It only
 * decides whether diagnostic tools are shown; the server records the same
 * traces, spans and context snapshots either way.
 */
const key = "rushdino-web-developer-mode-v1";
const eventName = "rushdino-developer-mode-change";

export function getDeveloperMode(): boolean {
  try {
    return localStorage.getItem(key) === "on";
  } catch {
    return false;
  }
}

export function subscribeDeveloperMode(listener: () => void) {
  window.addEventListener("storage", listener);
  window.addEventListener(eventName, listener);
  return () => {
    window.removeEventListener("storage", listener);
    window.removeEventListener(eventName, listener);
  };
}

export function changeDeveloperMode(enabled: boolean) {
  try {
    if (enabled) localStorage.setItem(key, "on");
    else localStorage.removeItem(key);
  } catch {
    // Storage can be unavailable; the event still updates this tab.
  }
  window.dispatchEvent(new Event(eventName));
}

export function useDeveloperMode(): boolean {
  return useSyncExternalStore(
    subscribeDeveloperMode,
    getDeveloperMode,
    () => false,
  );
}
