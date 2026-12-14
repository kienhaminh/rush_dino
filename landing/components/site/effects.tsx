"use client";

import { useEffect } from "react";

/**
 * Page-wide motion that needs the browser, kept in one place so the sections stay server components:
 * - `data-reveal`: the element fades up once it scrolls into view (CSS in globals.css).
 * - `.spotlight`: a soft light follows the pointer across the card.
 */
export function PageEffects() {
  useEffect(() => {
    const motionQuery = window.matchMedia("(prefers-reduced-motion: reduce)");
    let cleanup = () => {};

    const sync = () => {
      cleanup();
      if (motionQuery.matches) {
        cleanup = () => {};
        return;
      }

      const io = new IntersectionObserver(
        (entries) => {
          for (const entry of entries) {
            if (!entry.isIntersecting) continue;
            entry.target.setAttribute("data-shown", "");
            io.unobserve(entry.target);
          }
        },
        { rootMargin: "0px 0px -12% 0px", threshold: 0.12 },
      );
      document.querySelectorAll("[data-reveal]").forEach((node) => io.observe(node));

      const onMove = (event: PointerEvent) => {
        const card = (event.target as Element | null)?.closest<HTMLElement>(".spotlight");
        if (!card) return;
        const box = card.getBoundingClientRect();
        card.style.setProperty("--mx", `${event.clientX - box.left}px`);
        card.style.setProperty("--my", `${event.clientY - box.top}px`);
      };
      document.addEventListener("pointermove", onMove, { passive: true });

      cleanup = () => {
        io.disconnect();
        document.removeEventListener("pointermove", onMove);
      };
    };

    sync();
    motionQuery.addEventListener("change", sync);

    return () => {
      motionQuery.removeEventListener("change", sync);
      cleanup();
    };
  }, []);

  return null;
}
