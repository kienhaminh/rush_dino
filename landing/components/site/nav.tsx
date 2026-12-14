"use client";

import Image from "next/image";
import { useSyncExternalStore, type MouseEvent } from "react";
import { DOCS_URL, ExternalArrow, GitHubMark, REPO_URL } from "./links";
import { ThemeToggle } from "./theme";

const LINKS = [
  { href: "#why", label: "Why RushDino" },
  { href: "#features", label: "Features" },
  { href: "#how", label: "How it works" },
];

function subscribeScroll(listener: () => void) {
  window.addEventListener("scroll", listener, { passive: true });
  return () => window.removeEventListener("scroll", listener);
}

const isScrolled = () => window.scrollY > 12;

function scrollToSection(e: MouseEvent<HTMLAnchorElement>, href: string) {
  if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button !== 0) return;
  e.preventDefault();
  const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  const behavior: ScrollBehavior = reduced ? "auto" : "smooth";
  if (href === "#top") {
    window.scrollTo({ top: 0, behavior });
  } else {
    document.getElementById(href.slice(1))?.scrollIntoView({ behavior });
  }
  if (window.location.hash) {
    window.history.replaceState(null, "", window.location.pathname + window.location.search);
  }
}

/** The top bar: transparent at the top of the page, subtle glass blur once scrolled. */
export function Nav() {
  const scrolled = useSyncExternalStore(subscribeScroll, isScrolled, () => false);

  return (
    <header className="fixed inset-x-0 top-0 z-40">
      <div
        aria-hidden
        data-scrolled={scrolled ? "true" : "false"}
        className="site-nav-backdrop pointer-events-none absolute inset-0 border-b border-hair bg-[color-mix(in_srgb,var(--canvas)_75%,transparent)] backdrop-blur-md backdrop-saturate-150"
      />
      <div className="relative mx-auto flex h-16 max-w-[1160px] items-center gap-2 px-5 sm:px-8">
        <a href="#top" onClick={(e) => scrollToSection(e, "#top")} className="flex items-center gap-2.5 rounded-[8px] py-1 pr-2">
          <Image src="/app-icon.png" alt="" width={28} height={28} className="size-7" priority />
          <span className="text-[16px] font-semibold tracking-[-0.01em]">RushDino</span>
        </a>
        <nav aria-label="Sections" className="mx-auto hidden items-center gap-1 md:flex">
          {LINKS.map((link) => (
            <a
              key={link.href}
              href={link.href}
              onClick={(e) => scrollToSection(e, link.href)}
              className="rounded-[8px] px-3 py-1.5 text-[14px] text-fg-muted transition-colors hover:bg-tonal hover:text-fg"
            >
              {link.label}
            </a>
          ))}
          <a
            href={DOCS_URL}
            target="_blank"
            rel="noopener noreferrer"
            className="inline-flex items-center gap-1 rounded-[8px] px-3 py-1.5 text-[14px] text-fg-muted transition-colors hover:bg-tonal hover:text-fg"
          >
            Docs
            <ExternalArrow className="opacity-70" />
          </a>
        </nav>
        <span className="flex-1 md:hidden" />
        <ThemeToggle />
        <a
          href={REPO_URL}
          className="flex h-9 items-center gap-2 rounded-[10px] border border-hair2 px-3 text-[14px] font-medium transition-colors hover:bg-tonal"
        >
          <GitHubMark className="size-4" />
          <span className="hidden sm:inline">GitHub</span>
          <span className="sr-only sm:hidden">RushDino on GitHub</span>
        </a>
      </div>
    </header>
  );
}
