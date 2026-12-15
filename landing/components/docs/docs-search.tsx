"use client";

import { useRouter } from "next/navigation";
import { useEffect, useMemo, useRef, useState } from "react";
import type { DocsSearchEntry } from "@/lib/docs";
import { ScrollArea } from "./scroll-area";

type Props = {
  entries: DocsSearchEntry[];
  basePath: "" | "/docs";
  open: boolean;
  onClose: () => void;
};

function docHref(slug: string, basePath: "" | "/docs"): string {
  return slug === "index" ? basePath || "/" : `${basePath}/${slug}`;
}

function scoreEntry(entry: DocsSearchEntry, tokens: string[]): number {
  if (tokens.length === 0) return 1;
  const title = entry.title.toLowerCase();
  const desc = entry.description.toLowerCase();
  const headings = entry.headings.join(" ").toLowerCase();
  const excerpt = entry.excerpt.toLowerCase();

  let score = 0;
  for (const t of tokens) {
    if (title.includes(t)) score += 10;
    else if (headings.includes(t)) score += 6;
    else if (desc.includes(t)) score += 4;
    else if (excerpt.includes(t)) score += 1;
    else return 0;
  }
  return score;
}

export function DocsSearchModal({ entries, basePath, open, onClose }: Props) {
  const router = useRouter();
  const inputRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);

  const results = useMemo(() => {
    const tokens = query
      .trim()
      .toLowerCase()
      .split(/\s+/)
      .filter(Boolean);
    if (tokens.length === 0) return entries.slice(0, 8);
    return entries
      .map((entry) => ({ entry, score: scoreEntry(entry, tokens) }))
      .filter((item) => item.score > 0)
      .sort((a, b) => b.score - a.score)
      .slice(0, 10)
      .map((item) => item.entry);
  }, [entries, query]);

  useEffect(() => {
    if (!open) return;
    const id = requestAnimationFrame(() => inputRef.current?.focus());
    return () => cancelAnimationFrame(id);
  }, [open]);

  useEffect(() => {
    if (!open) return;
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

    return () => {
      body.style.overflow = prevOverflow;
      body.style.paddingRight = prevPaddingRight;
      documentElement.style.overscrollBehavior = prevOverscroll;
    };
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        onClose();
      } else if (e.key === "ArrowDown") {
        e.preventDefault();
        setActiveIndex((i) => (results.length ? (i + 1) % results.length : 0));
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        setActiveIndex((i) => (results.length ? (i - 1 + results.length) % results.length : 0));
      } else if (e.key === "Enter" && results[activeIndex]) {
        e.preventDefault();
        router.push(docHref(results[activeIndex].slug, basePath));
        onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, results, activeIndex, router, basePath, onClose]);

  if (!open) return null;

  return (
    <div
      className="docs-overlay fixed inset-0 z-50 flex items-start justify-center overscroll-contain bg-black/45 px-4 pt-[12vh] backdrop-blur-[2px]"
      role="dialog"
      aria-modal="true"
      aria-label="Search documentation"
      onClick={onClose}
    >
      <div
        className="docs-dialog-panel w-full max-w-[560px] overflow-hidden rounded-[14px] border border-hair2 bg-raised shadow-float"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center gap-2.5 border-b border-hair px-4 py-3">
          <svg
            viewBox="0 0 24 24"
            width={16}
            height={16}
            fill="none"
            stroke="currentColor"
            strokeWidth={2}
            strokeLinecap="round"
            strokeLinejoin="round"
            className="shrink-0 text-icon"
            aria-hidden
          >
            <circle cx="11" cy="11" r="8" />
            <path d="m21 21-4.3-4.3" />
          </svg>
          <input
            ref={inputRef}
            type="search"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setActiveIndex(0);
            }}
            placeholder="Search RushDino docs…"
            className="w-full bg-transparent text-[14px] text-fg placeholder:text-fg-subtle focus:outline-none"
          />
          <kbd className="rounded-[5px] border border-hair2 bg-item px-1.5 py-0.5 font-mono text-[11px] text-fg-subtle">
            Esc
          </kbd>
        </div>

        <ScrollArea className="max-h-[360px]">
          <ul className="p-2" role="listbox">
            {results.length === 0 ? (
              <li className="px-3 py-8 text-center text-[13px] text-fg-subtle">
                No matching pages for &ldquo;{query}&rdquo;.
              </li>
            ) : (
              results.map((entry, idx) => {
                const selected = idx === activeIndex;
                return (
                  <li key={entry.slug}>
                    <button
                      type="button"
                      onMouseEnter={() => setActiveIndex(idx)}
                      onClick={() => {
                        router.push(docHref(entry.slug, basePath));
                        onClose();
                      }}
                      className={`flex w-full flex-col gap-0.5 rounded-[10px] px-3 py-2.5 text-left transition-colors ${
                        selected ? "bg-accent-surface text-fg" : "hover:bg-tonal"
                      }`}
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className={`text-[14px] font-medium ${selected ? "text-accent-text" : "text-fg"}`}>
                          {entry.title}
                        </span>
                        <span className="shrink-0 text-[11px] font-medium text-fg-subtle">{entry.group}</span>
                      </div>
                      {entry.description ? (
                        <span className="line-clamp-1 text-[12px] text-fg-muted">{entry.description}</span>
                      ) : null}
                    </button>
                  </li>
                );
              })
            )}
          </ul>
        </ScrollArea>
      </div>
    </div>
  );
}
