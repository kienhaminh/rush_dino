"use client";

import { useEffect } from "react";

export function DocsArticleEffects({ slug }: { slug: string }) {
  useEffect(() => {
    const cleanups: (() => void)[] = [];

    // 1. Copy-to-clipboard for code blocks
    const liveRegion = document.createElement("div");
    liveRegion.setAttribute("role", "status");
    liveRegion.setAttribute("aria-live", "polite");
    liveRegion.setAttribute("aria-atomic", "true");
    liveRegion.className = "sr-only";
    document.body.appendChild(liveRegion);
    cleanups.push(() => liveRegion.remove());

    const copyButtons = document.querySelectorAll<HTMLButtonElement>("[data-copy-code]");
    for (const btn of copyButtons) {
      const block = btn.closest(".docs-code-block");
      const lang = block?.getAttribute("data-lang");
      const defaultLabel = lang && lang !== "text" ? `Copy ${lang} code` : "Copy code";
      if (!btn.hasAttribute("aria-label")) {
        btn.setAttribute("aria-label", defaultLabel);
      }

      let resetTimer: number | undefined;
      const onClick = async () => {
        const code = block?.querySelector("pre code")?.textContent ?? "";
        if (!code) return;
        try {
          await navigator.clipboard.writeText(code);
          if (resetTimer !== undefined) {
            window.clearTimeout(resetTimer);
          }
          btn.textContent = "Copied";
          btn.dataset.copied = "true";
          btn.setAttribute("aria-label", "Copied to clipboard");
          liveRegion.textContent = "Copied to clipboard";
          resetTimer = window.setTimeout(() => {
            btn.textContent = "Copy";
            delete btn.dataset.copied;
            btn.setAttribute("aria-label", defaultLabel);
            liveRegion.textContent = "";
            resetTimer = undefined;
          }, 1600);
        } catch {
          liveRegion.textContent = "Failed to copy code";
        }
      };
      btn.addEventListener("click", onClick);
      cleanups.push(() => {
        btn.removeEventListener("click", onClick);
        if (resetTimer !== undefined) {
          window.clearTimeout(resetTimer);
        }
      });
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
