import { useEffect } from "react";
import { useLocation } from "react-router-dom";
import { reloadIfRebuilt } from "@/lib/buildFreshness";

const runningEntry =
  document.querySelector('script[type="module"][src]')?.getAttribute("src") ??
  null;
const checkBuild = () => void reloadIfRebuilt(runningEntry);

/** Runs `check` (default: reload onto a rebuilt app) on each route change (the
 * router uses pushState, which fires no hashchange) and when an old lazy chunk
 * is gone. */
export function ReloadOnRebuild({
  check = checkBuild,
}: {
  check?: () => void;
}) {
  const { pathname } = useLocation();
  useEffect(check, [check, pathname]);
  useEffect(() => {
    window.addEventListener("vite:preloadError", check);
    return () => window.removeEventListener("vite:preloadError", check);
  }, [check]);
  return null;
}
