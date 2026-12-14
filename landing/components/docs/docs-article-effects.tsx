"use client";

import { useEffect } from "react";

export function DocsArticleEffects({ slug }: { slug: string }) {
  useEffect(() => {
    const cleanups: (() => void)[] = [];

    // 1. Copy-to-clipboard for code blocks
    const copyButtons = document.querySelectorAll<HTMLButtonElement>("[data-copy-code]");
    for (const btn of copyButtons) {
      const onClick = async () => {
        const block = btn.closest(".docs-code-block");
        const code = block?.querySelector("pre code")?.textContent ?? "";
        if (!code) return;
        try {
          await navigator.clipboard.writeText(code);
          btn.textContent = "Copied";
          btn.dataset.copied = "true";
          setTimeout(() => {
            btn.textContent = "Copy";
            delete btn.dataset.copied;
          }, 1600);
        } catch {
          // Ignore clipboard permission errors
        }
      };
      btn.addEventListener("click", onClick);
      cleanups.push(() => btn.removeEventListener("click", onClick));
    }

    // 2. Spotlight pointer tracking for <Card> blocks
    const cards = document.querySelectorAll<HTMLElement>(".docs-card.spotlight");
    for (const card of cards) {
      const onMove = (e: PointerEvent) => {
        const rect = card.getBoundingClientRect();
        card.style.setProperty("--mx", `${e.clientX - rect.left}px`);
        card.style.setProperty("--my", `${e.clientY - rect.top}px`);
      };
      card.addEventListener("pointermove", onMove);
      cleanups.push(() => card.removeEventListener("pointermove", onMove));
    }

    return () => {
      for (const fn of cleanups) fn();
    };
  }, [slug]);

  return null;
}
