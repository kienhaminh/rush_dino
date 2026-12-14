import Image from "next/image";
import type { CSSProperties } from "react";
import { DOCS_URL, DownloadSoon, ExternalArrow, GitHubButton, LICENSE_URL, RELEASES_URL, REPO_URL } from "./links";
import { BotAvatar, type BotId } from "./team";

/** The team circling Dino on the closing band: two rings turning opposite ways. */
const RINGS: { size: number; reverse?: boolean; bots: { bot: BotId; angle: number; px: number }[] }[] = [
  { size: 270, bots: [{ bot: "anky", angle: 200, px: 52 }, { bot: "steg", angle: 20, px: 48 }] },
  { size: 410, reverse: true, bots: [{ bot: "cera", angle: 130, px: 46 }, { bot: "para", angle: 320, px: 50 }] },
];

/** The closing call. Always dark, so the page ends on one strong note. */
export function Closing() {
  return (
    <section id="download" aria-labelledby="download-title" className="relative overflow-hidden bg-[#09090F] px-5 pt-20 pb-28 text-center text-white sm:px-8 sm:pt-24 sm:pb-32">
      <div aria-hidden className="pointer-events-none absolute inset-0">
        <div className="absolute inset-0 bg-[radial-gradient(rgb(255_255_255/0.07)_1px,transparent_1.4px)] [background-size:24px_24px] [mask-image:radial-gradient(ellipse_60%_55%_at_50%_40%,#000,transparent_80%)]" />
        <div className="absolute top-[180px] left-1/2 h-[640px] w-[980px] -translate-x-1/2 -translate-y-1/2 rounded-full bg-[radial-gradient(closest-side,rgb(91_91_214/0.5),transparent)]" />
        <div className="absolute top-[260px] left-[62%] h-[420px] w-[560px] -translate-y-1/2 rounded-full bg-[radial-gradient(closest-side,rgb(172_123_232/0.25),transparent)]" />
        <div className="absolute inset-x-0 top-0 h-px bg-[linear-gradient(90deg,transparent,rgb(139_147_255/0.5),transparent)]" />
      </div>

      <div className="relative mx-auto max-w-[720px]">
        <div aria-hidden className="relative mx-auto h-[330px] w-[330px] scale-[0.8] sm:h-[430px] sm:w-[430px] sm:scale-100">
          {RINGS.map((ring) => (
            <div
              key={ring.size}
              className={`orbit absolute top-1/2 left-1/2 rounded-full border border-white/10 ${ring.reverse ? "orbit-reverse" : ""}`}
              style={{ width: ring.size, height: ring.size, marginLeft: -ring.size / 2, marginTop: -ring.size / 2 }}
            >
              {ring.bots.map((b) => {
                const r = ring.size / 2;
                const rad = (b.angle * Math.PI) / 180;
                return (
                  <span
                    key={b.bot}
                    className="absolute -translate-x-1/2 -translate-y-1/2"
                    style={{ left: r + r * Math.cos(rad), top: r + r * Math.sin(rad) }}
                  >
                    <span className="block">
                      <BotAvatar bot={b.bot} presence="rest" size={b.px} />
                    </span>
                  </span>
                );
              })}
            </div>
          ))}
          <div className="absolute top-1/2 left-1/2 size-[210px] -translate-x-1/2 -translate-y-1/2 rounded-full bg-[radial-gradient(closest-side,rgb(101_132_255/0.45),transparent)]" />
          {/* eslint-disable-next-line @next/next/no-img-element -- a static portrait rendered by the app's avatar renderer */}
          <img
            src="/bots/dino-hello.webp"
            alt=""
            width={156}
            height={156}
            className="float absolute top-1/2 left-1/2 -mt-[78px] -ml-[78px] size-[156px]"
            draggable={false}
          />
        </div>

        <h2
          id="download-title"
          data-reveal
          className="mt-4 bg-[linear-gradient(180deg,#FFFFFF_35%,#B4BBFF)] bg-clip-text text-[clamp(2.4rem,1.3rem+3.2vw,4.25rem)] leading-[1.04] font-[650] tracking-[-0.035em] text-balance text-transparent"
        >
          Host your own AI team.
        </h2>
        <p data-reveal className="mx-auto mt-5 max-w-[32rem] text-[1.0625rem] leading-[1.6] text-white/65" style={{ "--delay": "80ms" } as CSSProperties}>
          RushDino is free and open source. Download the Mac app from GitHub Releases or self-host the server on your own machine.
        </p>
        <div data-reveal className="mt-9 flex flex-wrap items-center justify-center gap-3" style={{ "--delay": "160ms" } as CSSProperties}>
          <GitHubButton />
          <DownloadSoon tone="dark" />
        </div>
      </div>
    </section>
  );
}

export function Footer() {
  return (
    <footer className="border-t border-hair px-5 py-10 sm:px-8">
      <div className="mx-auto flex max-w-[1160px] flex-wrap items-center gap-x-6 gap-y-3 text-[14px] text-fg-subtle">
        <span className="flex items-center gap-2 font-semibold text-fg">
          <Image src="/app-icon.png" alt="" width={20} height={20} className="size-5" />
          RushDino
        </span>
        <a href={DOCS_URL} target="_blank" rel="noopener noreferrer" className="inline-flex items-center gap-1 transition-colors hover:text-fg">
          Docs
          <ExternalArrow className="opacity-70" />
        </a>
        <a href={REPO_URL} className="transition-colors hover:text-fg">
          GitHub
        </a>
        <a href={RELEASES_URL} className="transition-colors hover:text-fg">
          Releases
        </a>
        <a href={LICENSE_URL} className="transition-colors hover:text-fg">
          MIT License
        </a>
        <span className="flex-1" />
        <span>© 2026 RushDino contributors</span>
      </div>
    </footer>
  );
}
