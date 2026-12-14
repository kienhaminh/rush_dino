import { NextRequest, NextResponse } from "next/server";

const STATIC_PREFIXES = ["/_next/", "/api/", "/bots/", "/logos/"];
const STATIC_FILES = new Set(["/app-icon.png", "/icon.png", "/favicon.ico", "/robots.txt", "/sitemap.xml"]);

function isStaticPath(pathname: string): boolean {
  if (STATIC_FILES.has(pathname)) return true;
  if (STATIC_PREFIXES.some((prefix) => pathname.startsWith(prefix))) return true;
  return /\.[a-zA-Z0-9]+$/.test(pathname);
}

/**
 * Routes `docs.rushdino.app` (and `docs.localhost`) to `/docs-site/*` at the root path,
 * while keeping `/docs/*` on the main landing host and redirecting direct `/docs-site` visits.
 */
export function proxy(request: NextRequest) {
  const { pathname } = request.nextUrl;
  if (isStaticPath(pathname)) {
    return NextResponse.next();
  }

  const rawHost = request.headers.get("host") ?? request.nextUrl.hostname;
  const host = rawHost.split(":")[0].toLowerCase();
  const isDocsHost =
    host === "docs.rushdino.app" || host.startsWith("docs.localhost") || host.startsWith("docs.");

  if (isDocsHost) {
    if (pathname === "/docs") {
      return NextResponse.redirect(new URL("/", request.url), 308);
    }
    if (pathname.startsWith("/docs/")) {
      return NextResponse.redirect(new URL(pathname.slice("/docs".length), request.url), 308);
    }
    if (pathname === "/") {
      return NextResponse.rewrite(new URL("/docs-site", request.url));
    }
    if (!pathname.startsWith("/docs-site")) {
      return NextResponse.rewrite(new URL(`/docs-site${pathname}`, request.url));
    }
    return NextResponse.next();
  }

  if (
    pathname === "/docs" ||
    pathname.startsWith("/docs/") ||
    pathname === "/docs-site" ||
    pathname.startsWith("/docs-site/")
  ) {
    const subPath = pathname.replace(/^\/docs(?:-site)?/, "") || "/";
    if (host === "localhost" || host === "127.0.0.1") {
      const port = request.nextUrl.port ? `:${request.nextUrl.port}` : "";
      return NextResponse.redirect(
        new URL(`${request.nextUrl.protocol}//docs.localhost${port}${subPath}`),
        308,
      );
    }
    return NextResponse.redirect(new URL(`https://docs.rushdino.app${subPath}`), 308);
  }

  return NextResponse.next();
}

export const config = {
  matcher: ["/((?!_next/static|_next/image|favicon.ico).*)"],
};
