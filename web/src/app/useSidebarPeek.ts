import { useEffect, useRef, useState } from "react";

/**
 * Hovering Home peeks at the closed sidebar; a short grace period lets the
 * pointer cross from the rail onto it. The peek is held per address, so
 * following a link ends it. Once a peek ends the sidebar hides at once
 * (`hideNow`); only the toggle slides it.
 */
export function useSidebarPeek(open: boolean, here: string, grace = 200) {
  const [state, setState] = useState<{ at: string; on: boolean } | null>(null);
  // Pinning forgets the peek, so the next close slides again.
  if (open && state) setState(null);
  const peeking = !open && !!state?.on && state.at === here;
  const hideNow = !open && state !== null && !peeking;
  const end = () => setState((s) => s && { ...s, on: false });
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const peek = (show: boolean) => {
    clearTimeout(timer.current);
    if (show) setState({ at: here, on: true });
    else timer.current = setTimeout(end, grace);
  };
  useEffect(() => {
    if (!peeking) return;
    const close = (event: KeyboardEvent) => {
      if (event.key === "Escape") end();
    };
    document.addEventListener("keydown", close);
    return () => document.removeEventListener("keydown", close);
  }, [peeking]);
  return { peeking, hideNow, peek };
}
