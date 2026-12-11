"use client";

import Image from "next/image";
import { DownloadSoon, GitHubIcon, LICENSE_URL, REPO_URL } from "./links";
import { Slide } from "./slide";

export function GetStarted() {
  return (
    <Slide id="start" label="Get started" className="flex flex-col items-center text-center">
      <span className="relative">
        <span
          aria-hidden
          className="absolute -inset-14 rounded-full"
          style={{ background: "radial-gradient(closest-side, var(--glow), transparent)" }}
        />
        <Image src="/mascot.png" alt="" width={200} height={200} className="bob relative size-32 sm:size-44 short:size-32" />
      </span>
      <h2 className="display mt-4 max-w-[12ch] text-fg">Coming soon to your Mac.</h2>
      <p className="mt-5 max-w-[30rem] text-[17px] leading-relaxed text-fg-muted short:mt-4">
        Windows comes next. Follow along on GitHub to hear when the Mac release is out.
      </p>
      <div className="mt-7 flex flex-wrap items-center justify-center gap-3 short:mt-5">
        <DownloadSoon />
        <a
          href={REPO_URL}
          className="inline-flex h-12 items-center gap-2.5 rounded-xl bg-primary px-5 font-semibold text-on-primary transition-colors hover:bg-primary-hover"
        >
          <GitHubIcon className="size-[18px]" />
          Follow on GitHub
        </a>
      </div>
      <footer className="mt-14 flex flex-wrap items-center justify-center gap-x-5 gap-y-2 text-sm text-fg-subtle short:mt-10">
        <span className="flex items-center gap-2 font-semibold text-fg">
          <Image src="/app-icon.png" alt="" width={20} height={20} className="size-5" />
          RushDino
        </span>
        <a href={LICENSE_URL} className="transition-colors hover:text-fg">
          MIT License
        </a>
        <a href={REPO_URL} className="transition-colors hover:text-fg">
          GitHub
        </a>
        <span>© 2026 RushDino Contributors</span>
      </footer>
    </Slide>
  );
}
