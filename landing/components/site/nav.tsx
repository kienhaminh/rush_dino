"use client";

import { motion } from "motion/react";
import Image from "next/image";
import { GitHubIcon, REPO_URL } from "./links";
import { slideIndex } from "./slides";
import { goToSlide, useActiveSlide } from "./story-store";
import { ThemeToggle } from "./theme";

const LINKS = [
  { id: "agents", label: "Agents" },
  { id: "workflows", label: "Workflows" },
  { id: "memory", label: "Memory" },
  { id: "models", label: "Models" },
  { id: "safety", label: "Safety" },
];

export function Nav() {
  const active = useActiveSlide();
  const index = slideIndex(active);

  return (
    <header
      className={`fixed inset-x-0 top-0 z-50 transition-[background-color,border-color] duration-300 ${
        index > 0 ? "border-b border-line bg-canvas/75 backdrop-blur-xl" : "border-b border-transparent"
      }`}
    >
      <nav className="mx-auto flex h-16 max-w-[1240px] items-center justify-between px-5 sm:px-6" aria-label="Main">
        <a
          href="#top"
          onClick={(e) => {
            e.preventDefault();
            goToSlide("top");
          }}
          className="flex items-center gap-2 text-[17px] font-semibold tracking-[-0.02em] text-fg"
        >
          <Image src="/app-icon.png" alt="" width={28} height={28} priority className="size-7" />
          RushDino
        </a>
        <ul className="hidden items-center gap-1 lg:flex">
          {LINKS.map((link) => {
            const current = link.id === active;
            return (
              <li key={link.id}>
                <a
                  href={`#${link.id}`}
                  aria-current={current ? "true" : undefined}
                  onClick={(e) => {
                    e.preventDefault();
                    goToSlide(link.id);
                  }}
                  className={`relative rounded-[var(--radius-md)] px-3 py-2 text-sm transition-colors hover:bg-fill hover:text-fg ${
                    current ? "text-fg" : "text-fg-muted"
                  }`}
                >
                  {link.label}
                  {current && (
                    <motion.span
                      layoutId="nav-current"
                      className="absolute inset-x-3 -bottom-px h-0.5 rounded-full bg-accent"
                      transition={{ type: "spring", stiffness: 420, damping: 36 }}
                    />
                  )}
                </a>
              </li>
            );
          })}
        </ul>
        <div className="flex items-center gap-2">
          <ThemeToggle />
          <a
            href={REPO_URL}
            className="inline-flex h-9 items-center gap-2 rounded-[var(--radius-md)] border border-line-strong bg-surface-raised px-3.5 text-sm font-medium text-fg transition-colors hover:bg-fill"
          >
            <GitHubIcon className="size-4" />
            GitHub
          </a>
        </div>
      </nav>
    </header>
  );
}
