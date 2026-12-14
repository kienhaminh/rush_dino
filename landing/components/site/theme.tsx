"use client";

import { useSyncExternalStore } from "react";
import { Icon } from "./icons";

type Theme = "light" | "dark";

function subscribe(listener: () => void) {
  const observer = new MutationObserver(listener);
  observer.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
  return () => observer.disconnect();
}

const current = (): Theme => (document.documentElement.dataset.theme === "dark" ? "dark" : "light");

export function ThemeToggle() {
  const theme = useSyncExternalStore(subscribe, current, () => "light" as Theme);
  const next: Theme = theme === "dark" ? "light" : "dark";
  const label = `Switch to ${next} appearance`;

  return (
    <button
      type="button"
      onClick={() => {
        localStorage.setItem("theme", next);
        document.documentElement.dataset.theme = next;
        document.querySelector('meta[name="color-scheme"]')?.setAttribute("content", next);
      }}
      aria-label={label}
      title={label}
      className="flex size-7 items-center justify-center rounded-[6px] text-icon transition-colors hover:bg-tonal hover:text-fg"
    >
      <Icon name={theme === "dark" ? "sun" : "moon"} size={16} />
    </button>
  );
}
