import { useEffect } from "react";
import { useLocation } from "react-router-dom";
import { reloadIfRebuilt } from "@/lib/buildFreshness";

const runningEntry =
  document.querySelector('script[type="module"][src]')?.getAttribute("src") ??
  null;
const checkBuild = () => void reloadIfRebuilt(runningEntry);

/** Reloads onto a rebuilt app on each route change (the router uses
 * pushState, which fires no hashchange) or when an old lazy chunk is gone. */
export function ReloadOnRebuild() {
  const { pathname } = useLocation();
  useEffect(checkBuild, [pathname]);
  useEffect(() => {
    window.addEventListener("vite:preloadError", checkBuild);
    return () => window.removeEventListener("vite:preloadError", checkBuild);
  }, []);
  return null;
}
