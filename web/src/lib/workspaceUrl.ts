/** Upgrade old hash links without changing ordinary paths or anchor links. */
export function workspaceUrl(url: URL): string {
  if (/^#\/(?![/\\])/.test(url.hash)) {
    const route = new URL(url.hash.slice(1), url.origin);
    if (route.origin === url.origin)
      return `${route.pathname}${route.search}${route.hash}`;
  }
  return `${url.pathname}${url.search}${url.hash}`;
}
