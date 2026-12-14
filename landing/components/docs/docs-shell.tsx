"use client";

import Image from "next/image";
import Link from "next/link";
import { usePathname } from "next/navigation";
import { useEffect, useState, type ReactNode } from "react";
import { GitHubMark, REPO_URL } from "@/components/site/links";
import { ThemeToggle } from "@/components/site/theme";
import type { DocsNavGroup, DocsSearchEntry, DocsTab } from "@/lib/docs";
import { DocsSearchModal } from "./docs-search";
import { ScrollArea } from "./scroll-area";

type Props = {
  tabs: DocsTab[];
  searchIndex: DocsSearchEntry[];
  basePath: "" | "/docs";
  children: ReactNode;
};

function navHref(slug: string, basePath: "" | "/docs"): string {
  return slug === "index" ? basePath || "/" : `${basePath}/${slug}`;
}

function isSlugActive(pathname: string, slug: string, basePath: "" | "/docs"): boolean {
  const cleanPath = pathname.replace(/\/+$/, "") || "/";
  if (basePath === "/docs") {
    if (slug === "index") return cleanPath === "/docs";
    return cleanPath === `/docs/${slug}`;
  }
  if (slug === "index") return cleanPath === "/" || cleanPath === "/docs-site";
  return cleanPath === `/${slug}` || cleanPath === `/docs-site/${slug}`;
}

function findActiveTab(tabs: DocsTab[], pathname: string, basePath: "" | "/docs"): DocsTab {
  for (const tab of tabs) {
    for (const group of tab.groups) {
      if (group.items.some((item) => isSlugActive(pathname, item.slug, basePath))) {
        return tab;
      }
    }
  }
  return tabs[0];
}

function SidebarGroups({
  groups,
  basePath,
  pathname,
  onNavigate,
}: {
  groups: DocsNavGroup[];
  basePath: "" | "/docs";
  pathname: string;
  onNavigate?: () => void;
}) {
  return (
    <div className="space-y-6">
      {groups.map((group) => (
        <div key={group.group}>
          <p className="mb-2 px-2.5 text-[11px] font-semibold tracking-[0.06em] text-fg-subtle uppercase">
            {group.group}
          </p>
          <ul className="space-y-0.5">
            {group.items.map((item) => {
              const active = isSlugActive(pathname, item.slug, basePath);
              return (
                <li key={item.slug}>
                  <Link
                    href={navHref(item.slug, basePath)}
                    onClick={onNavigate}
                    aria-current={active ? "page" : undefined}
                    className={`block rounded-[8px] px-2.5 py-1.5 text-[14px] transition-colors ${
                      active
                        ? "bg-accent-surface font-medium text-accent-text"
                        : "text-fg-muted hover:bg-tonal hover:text-fg"
                    }`}
                  >
                    {item.title}
                  </Link>
                </li>
              );
            })}
          </ul>
        </div>
      ))}
    </div>
  );
}

export function DocsShell({ tabs, searchIndex, basePath, children }: Props) {
  const pathname = usePathname() ?? "/";
  const [mobileOpen, setMobileOpen] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);

  const activeTab = findActiveTab(tabs, pathname, basePath);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setMobileOpen(false);
        setSearchOpen((prev) => !prev);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  useEffect(() => {
    if (!mobileOpen) return;
    const { body, documentElement } = document;
    const prevOverflow = body.style.overflow;
    const prevPaddingRight = body.style.paddingRight;
    const prevOverscroll = documentElement.style.overscrollBehavior;

    const scrollbarWidth = window.innerWidth - documentElement.clientWidth;
    if (scrollbarWidth > 0) {
      const computedPadding = Number.parseFloat(getComputedStyle(body).paddingRight) || 0;
      body.style.paddingRight = `${computedPadding + scrollbarWidth}px`;
    }
    body.style.overflow = "hidden";
    documentElement.style.overscrollBehavior = "contain";

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        setMobileOpen(false);
      }
    };
    window.addEventListener("keydown", onKeyDown);

    return () => {
      body.style.overflow = prevOverflow;
      body.style.paddingRight = prevPaddingRight;
      documentElement.style.overscrollBehavior = prevOverscroll;
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [mobileOpen]);

  const docsHomeHref = basePath || "/";
  const landingHomeHref = basePath === "" ? "https://rushdino.app" : "/";

  return (
    <div className="min-h-screen bg-canvas text-fg">
      <header className="sticky top-0 z-40 border-b border-hair bg-[color-mix(in_srgb,var(--canvas)_88%,transparent)] backdrop-blur-xl backdrop-saturate-150">
        <div className="mx-auto flex h-14 max-w-[1400px] items-center gap-3 px-4 sm:px-6 lg:px-8">
          <button
            type="button"
            onClick={() => setMobileOpen(true)}
            aria-label="Open documentation menu"
            aria-expanded={mobileOpen}
            aria-controls="docs-mobile-drawer"
            className="flex size-8 items-center justify-center rounded-[8px] text-fg-muted transition-colors hover:bg-tonal hover:text-fg lg:hidden"
          >
            <svg viewBox="0 0 24 24" width={18} height={18} fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" aria-hidden>
              <path d="M4 6h16M4 12h16M4 18h16" />
            </svg>
          </button>

          <Link href={docsHomeHref} className="flex items-center gap-2.5 rounded-[8px] py-1 pr-2">
            <Image src="/app-icon.png" alt="" width={24} height={24} className="size-6" priority />
            <span className="text-[15px] font-semibold tracking-[-0.01em]">RushDino</span>
            <span className="rounded-[5px] bg-accent-surface px-1.5 py-0.5 text-[11px] font-semibold text-accent-text">
              Docs
            </span>
          </Link>

          <div className="flex-1" />

          <button
            type="button"
            onClick={() => setSearchOpen(true)}
            className="flex h-8.5 w-full max-w-[260px] items-center justify-between gap-2 rounded-[10px] border border-hair2 bg-sunken px-3 text-[13px] text-fg-subtle transition-colors hover:border-border-strong hover:text-fg-muted"
          >
            <span className="flex items-center gap-2 truncate">
              <svg viewBox="0 0 24 24" width={14} height={14} fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" aria-hidden>
                <circle cx="11" cy="11" r="8" />
                <path d="m21 21-4.3-4.3" />
              </svg>
              <span className="truncate">Search docs…</span>
            </span>
            <kbd className="hidden rounded-[5px] border border-hair bg-canvas px-1.5 py-0.5 font-mono text-[11px] text-fg-subtle sm:inline-block">
              ⌘K
            </kbd>
          </button>

          <a
            href={landingHomeHref}
            className="hidden rounded-[8px] px-2.5 py-1.5 text-[13px] font-medium text-fg-muted transition-colors hover:bg-tonal hover:text-fg sm:inline-block"
          >
            Home
          </a>

          <ThemeToggle />

          <a
            href={REPO_URL}
            target="_blank"
            rel="noopener noreferrer"
            className="flex h-8.5 items-center gap-2 rounded-[10px] border border-hair2 px-3 text-[13px] font-medium transition-colors hover:bg-tonal"
          >
            <GitHubMark className="size-4" />
            <span className="hidden md:inline">GitHub</span>
            <span className="sr-only md:hidden">RushDino on GitHub</span>
          </a>
        </div>

        {/* Top section tab bar (OpenClaw style) */}
        <nav aria-label="Documentation sections" className="hidden border-t border-hair lg:block">
          <div className="mx-auto flex max-w-[1400px] items-center gap-1 px-8">
            {tabs.map((tab) => {
              const active = tab.id === activeTab.id;
              return (
                <Link
                  key={tab.id}
                  href={navHref(tab.firstSlug, basePath)}
                  aria-current={active ? "page" : undefined}
                  className={`relative px-3 py-2.5 text-[13.5px] transition-colors ${
                    active
                      ? "font-medium text-accent-text"
                      : "text-fg-muted hover:text-fg"
                  }`}
                >
                  {tab.label}
                  {active ? (
                    <span className="absolute inset-x-2 bottom-0 h-[2px] rounded-full bg-accent" />
                  ) : null}
                </Link>
              );
            })}
          </div>
        </nav>
      </header>

      {/* Mobile sidebar drawer (all tabs + groups) */}
      {mobileOpen ? (
        <div
          id="docs-mobile-drawer"
          className="fixed inset-0 z-50 flex lg:hidden"
          role="dialog"
          aria-modal="true"
          aria-label="Documentation navigation"
        >
          <div
            className="docs-overlay fixed inset-0 overscroll-contain bg-black/45"
            onClick={() => setMobileOpen(false)}
          />
          <div className="docs-drawer-panel relative z-10 flex h-full w-[280px] flex-col overscroll-contain border-r border-hair bg-canvas px-4 py-5 shadow-float">
            <div className="mb-5 flex items-center justify-between">
              <span className="text-[14px] font-semibold">Documentation</span>
              <button
                type="button"
                onClick={() => setMobileOpen(false)}
                aria-label="Close navigation"
                className="flex size-8 items-center justify-center rounded-[8px] text-fg-muted hover:bg-tonal hover:text-fg"
              >
                <svg viewBox="0 0 24 24" width={16} height={16} fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" aria-hidden>
                  <path d="M18 6 6 18M6 6l12 12" />
                </svg>
              </button>
            </div>
            <ScrollArea className="min-h-0 flex-1" viewportClassName="pr-2">
              <div className="space-y-8">
                {tabs.map((tab) => (
                  <div key={tab.id}>
                    <p className="mb-3 px-2.5 text-[12px] font-semibold text-fg">{tab.label}</p>
                    <SidebarGroups
                      groups={tab.groups}
                      basePath={basePath}
                      pathname={pathname}
                      onNavigate={() => setMobileOpen(false)}
                    />
                  </div>
                ))}
              </div>
            </ScrollArea>
          </div>
        </div>
      ) : null}

      <div className="mx-auto flex max-w-[1400px] gap-8 px-4 py-8 sm:px-6 lg:gap-10 lg:px-8 lg:py-10">
        <aside className="sticky top-28 hidden h-[calc(100vh-8rem)] w-[230px] shrink-0 self-start lg:block">
          <ScrollArea className="h-full" viewportClassName="pr-3">
            <nav aria-label="Section pages">
              <SidebarGroups
                groups={activeTab.groups}
                basePath={basePath}
                pathname={pathname}
              />
            </nav>
          </ScrollArea>
        </aside>

        <div className="min-w-0 flex-1">{children}</div>
      </div>

      {searchOpen ? (
        <DocsSearchModal
          entries={searchIndex}
          basePath={basePath}
          open={searchOpen}
          onClose={() => setSearchOpen(false)}
        />
      ) : null}
    </div>
  );
}
