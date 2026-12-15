"use client";

import { useEffect, useState } from "react";
import type { DocsTocItem } from "@/lib/docs-markdown";
import { ScrollArea } from "./scroll-area";

export function DocsToc({ items }: { items: DocsTocItem[] }) {
  const [observedId, setObservedId] = useState<string>("");
  const activeId = items.some((i) => i.id === observedId) ? observedId : (items[0]?.id ?? "");

  useEffect(() => {
    if (items.length === 0) return;

    const elements = items
      .map((item) => document.getElementById(item.id))
      .filter((el): el is HTMLElement => el !== null);

    if (elements.length === 0) return;

    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (entry.isIntersecting) {
            setObservedId(entry.target.id);
            break;
          }
        }
      },
      { rootMargin: "-80px 0px -70% 0px", threshold: 0.1 },
    );

    for (const el of elements) observer.observe(el);
    return () => observer.disconnect();
  }, [items]);

  if (items.length === 0) return null;

  return (
    <aside className="sticky top-28 hidden w-[220px] shrink-0 self-start xl:block">
      <ScrollArea className="max-h-[calc(100vh-8rem)]" viewportClassName="pr-3">
        <p className="mb-3 text-[11px] font-semibold tracking-[0.06em] text-fg-subtle uppercase">
          On this page
        </p>
        <ul className="space-y-1.5 border-l border-hair pl-3 text-[13px]">
          {items.map((item) => {
            const active = activeId === item.id;
            return (
              <li key={item.id} className={item.level === 3 ? "pl-3" : ""}>
                <a
                  href={`#${item.id}`}
                  aria-current={active ? "location" : undefined}
                  className={`block py-0.5 leading-snug transition-colors ${
                    active ? "font-medium text-accent-text" : "text-fg-muted hover:text-fg"
                  }`}
                >
                  {item.text}
                </a>
              </li>
            );
          })}
        </ul>
      </ScrollArea>
    </aside>
  );
}
