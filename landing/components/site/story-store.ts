"use client";

import { useEffect, useSyncExternalStore } from "react";
import { SLIDES } from "./slides";

let active = SLIDES[0].id;
const listeners = new Set<() => void>();

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

function setActive(id: string) {
  if (id === active) return;
  active = id;
  for (const listener of listeners) listener();
}

/** Id of the slide crossing the middle of the viewport. */
export function useActiveSlide() {
  return useSyncExternalStore(subscribe, () => active, () => SLIDES[0].id);
}

export function useSlideObserver() {
  useEffect(() => {
    let timer = 0;
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (!entry.isIntersecting) continue;
          const id = (entry.target as HTMLElement).id;
          window.clearTimeout(timer);
          timer = window.setTimeout(() => setActive(id), 160);
        }
      },
      { rootMargin: "-49% 0px -50% 0px" },
    );
    for (const el of document.querySelectorAll<HTMLElement>("[data-slide]")) observer.observe(el);
    return () => {
      window.clearTimeout(timer);
      observer.disconnect();
    };
  }, []);
}

export function goToSlide(id: string) {
  const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  document.getElementById(id)?.scrollIntoView({ behavior: reduced ? "auto" : "smooth" });
  history.replaceState(null, "", id === SLIDES[0].id ? location.pathname : `#${id}`);
}
