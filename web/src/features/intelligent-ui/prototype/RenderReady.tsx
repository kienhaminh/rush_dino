import { useLayoutEffect } from "react";

export function RenderReady({ onReady }: { onReady: () => void }) {
  // WebKit pauses animation frames while occluded; readiness means DOM commit.
  useLayoutEffect(onReady, [onReady]);
  return null;
}
