import {
  useCallback,
  useState,
  type PointerEvent as ReactPointerEvent,
} from "react";

const WIDTH_KEY = "rushdino.build.sidePanelWidth";
const OPEN_KEY = "rushdino.build.sidePanelOpen";
export const SIDE_PANEL_MIN = 280;
export const SIDE_PANEL_MAX = 720;
const DEFAULT_WIDTH = 300;

function readStored(key: string): string | null {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeStored(key: string, value: string) {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // A private window or blocked storage only forgets the layout.
  }
}

export function clampWidth(width: number): number {
  return Math.min(SIDE_PANEL_MAX, Math.max(SIDE_PANEL_MIN, Math.round(width)));
}

/** The desktop side panel's width and whether it is open, remembered per browser. */
export function useSidePanelLayout() {
  const [width, setWidth] = useState(() => {
    const stored = Number(readStored(WIDTH_KEY));
    return Number.isFinite(stored) && stored > 0
      ? clampWidth(stored)
      : DEFAULT_WIDTH;
  });
  const [open, setOpenState] = useState(() => readStored(OPEN_KEY) !== "false");

  const setOpen = useCallback((next: boolean) => {
    setOpenState(next);
    writeStored(OPEN_KEY, String(next));
  }, []);

  /** Drags the panel's left edge: moving left widens it. */
  const onResizeStart = useCallback(
    (event: ReactPointerEvent<HTMLDivElement>) => {
      event.preventDefault();
      const startX = event.clientX;
      // Start from the width on screen: a narrow window can show less than the stored width.
      const shown =
        event.currentTarget.parentElement?.getBoundingClientRect().width;
      const startWidth = shown ? clampWidth(shown) : width;
      let latest = startWidth;
      const move = (e: PointerEvent) => {
        latest = clampWidth(startWidth + (startX - e.clientX));
        setWidth(latest);
      };
      const up = () => {
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", up);
        document.body.style.removeProperty("cursor");
        writeStored(WIDTH_KEY, String(latest));
      };
      document.body.style.cursor = "col-resize";
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", up);
    },
    [width],
  );

  return { width, open, setOpen, onResizeStart };
}
