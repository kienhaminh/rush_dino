"use client";

import { HeroWindow } from "./hero-window";
import { DownloadSoon } from "./links";
import { Slide } from "./slide";
import { goToSlide, useActiveSlide } from "./story-store";

const TRAITS = [
  { name: "Native", note: "A real Mac app", icon: "M3 4.5h10v7H3zM3 6.5h10M6 13.5h4" },
  { name: "Fast", note: "Never a browser tab", icon: "M9 1.8 4 9h4l-1 5.2L12 7H8z" },
  { name: "Personal", note: "Remembers your work", icon: "M8 13.5s-5-3-5-6.8A2.7 2.7 0 0 1 8 5a2.7 2.7 0 0 1 5 1.7c0 3.8-5 6.8-5 6.8Z" },
  { name: "Multi-provider", note: "OpenAI, Anthropic, Ollama", icon: "M5 2.5v3M11 2.5v3M3.5 5.5h9v2a4.5 4.5 0 0 1-9 0zM8 12v2.5" },
];

export function Hero() {
  const active = useActiveSlide() === "top";
  return (
    <Slide id="top" label="Intro">
      <div>
        <div>
          <h1 className="display text-fg">Hand it off to RushDino.</h1>
          <p className="mt-5 max-w-[32rem] text-[17px] leading-relaxed text-fg-muted sm:text-lg short:mt-4">
            Tell it what needs doing. It splits the job up, puts its agents to work and checks with you before anything
            important.
          </p>
          <div className="mt-6 flex flex-wrap items-center gap-3 short:mt-4">
            <DownloadSoon />
            <a
              href="#agents"
              onClick={(e) => {
                e.preventDefault();
                goToSlide("agents");
              }}
              className="inline-flex h-12 items-center rounded-xl px-4 font-medium text-fg underline decoration-line-strong underline-offset-[6px] transition-colors hover:decoration-fg"
            >
              Take the tour
            </a>
          </div>
        </div>
        <ul className="mt-7 flex flex-wrap gap-x-5 gap-y-2 sm:gap-x-10 sm:gap-y-3 short:mt-4 short:gap-x-7">
          {TRAITS.map((t) => (
            <li key={t.name} className="flex items-start gap-2.5">
              <svg
                viewBox="0 0 16 16"
                className="mt-0.5 size-[18px] shrink-0 text-accent"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.4"
                strokeLinejoin="round"
                strokeLinecap="round"
                aria-hidden
              >
                <path d={t.icon} />
              </svg>
              <span>
                <span className="block font-semibold text-fg">{t.name}</span>
                <span className="hidden text-[13px] leading-snug whitespace-nowrap text-fg-muted sm:block short:hidden">{t.note}</span>
              </span>
            </li>
          ))}
        </ul>
      </div>
      <div className="mt-8 max-w-[880px] sm:mt-10 short:mt-4">
        <HeroWindow running={active} />
      </div>
    </Slide>
  );
}
