"use client";

import { useCallback, useSyncExternalStore } from "react";

/** A media query that reads `false` during hydration, so server and client markup match. */
export function useMedia(query: string) {
  const subscribe = useCallback(
    (onChange: () => void) => {
      const list = window.matchMedia(query);
      list.addEventListener("change", onChange);
      return () => list.removeEventListener("change", onChange);
    },
    [query],
  );
  return useSyncExternalStore(subscribe, () => window.matchMedia(query).matches, () => false);
}

export const useReducedMotion = () => useMedia("(prefers-reduced-motion: reduce)");
