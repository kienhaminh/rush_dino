import { useLayoutEffect } from "react";

export function RenderReady({ onReady }: { onReady: () => void }) {
  useLayoutEffect(onReady, [onReady]);
  return null;
}
