/** Keep workspace routes in the hash, including direct path entry links. */
export function workspaceUrl(url: URL): string {
  if (url.pathname === "/") return `${url.pathname}${url.search}${url.hash}`;
  const route = url.hash.startsWith("#/")
    ? url.hash
    : `#${url.pathname}${url.search}`;
  return `/${route}`;
}
