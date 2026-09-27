"use client";

import { SLIDES } from "./slides";
import { goToSlide, useActiveSlide } from "./story-store";

export function Pager() {
  const active = useActiveSlide();
  return (
    <nav
      aria-label="Slides"
      className="fixed top-1/2 right-3 z-30 hidden -translate-y-1/2 flex-col items-end gap-1 md:flex lg:right-5"
    >
      {SLIDES.map((slide) => {
        const current = slide.id === active;
        return (
          <a
            key={slide.id}
            href={`#${slide.id}`}
            aria-label={slide.label}
            aria-current={current ? "true" : undefined}
            onClick={(e) => {
              e.preventDefault();
              goToSlide(slide.id);
            }}
            className="group flex h-5 items-center gap-3"
          >
            <span className="pointer-events-none translate-x-1 font-mono text-[11px] text-fg-muted opacity-0 transition-all duration-200 group-hover:translate-x-0 group-hover:opacity-100 group-focus-visible:opacity-100">
              {slide.label}
            </span>
            <span
              className={`block w-1.5 rounded-full transition-all duration-300 ${
                current ? "h-5 bg-accent" : "h-1.5 bg-line-strong group-hover:bg-fg-subtle"
              }`}
            />
          </a>
        );
      })}
    </nav>
  );
}
