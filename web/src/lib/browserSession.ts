const STORAGE_KEY = "rushdino.browser-session";
const FRAGMENT_KEY = "rushdino-session";

/** Consume the launch credential before routing can copy the URL elsewhere. */
export function captureBrowserSession() {
  const url = new URL(window.location.href);
  const fragment = new URLSearchParams(url.hash.slice(1));
  if (!fragment.has(FRAGMENT_KEY)) return;
  const session = fragment.get(FRAGMENT_KEY);
  // Remove even an unusable credential from the address bar.
  url.hash = "";
  window.history.replaceState(
    window.history.state,
    "",
    url.pathname + url.search,
  );
  if (session) window.localStorage.setItem(STORAGE_KEY, session);
}

function browserSession() {
  if (typeof window === "undefined") return null;
  return window.localStorage.getItem(STORAGE_KEY);
}

/** Never disclose the workspace credential to another origin or to asset routes. */
export function sessionHeaders(path: string): Record<string, string> {
  if (typeof window === "undefined") return {};
  if (!/^https?:$/.test(window.location.protocol)) return {};
  const url = new URL(path, window.location.href);
  if (
    url.origin !== window.location.origin ||
    !url.pathname.startsWith("/api/")
  )
    return {};
  const session = browserSession();
  return session ? { "x-rushdino-session": session } : {};
}

export function dictationProtocols(): string[] {
  const session = browserSession();
  return session ? [`rushdino-session.${session}`] : [];
}
