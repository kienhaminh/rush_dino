"use client";

import Image from "next/image";
import { useState, type CSSProperties } from "react";
import { Icon, type IconName } from "./icons";
import { DownloadSoon, GitHubButton, GitHubMark, LICENSE_URL, RELEASES_URL, REPO_URL } from "./links";
import { BotAvatar, type BotId } from "./team";

const INSTALL = "curl -fsSL https://raw.githubusercontent.com/kienhaminh/rush_dino/main/scripts/install.sh | sudo bash -s -- --server";

const STEPS = [
  { title: "Run the server", body: "On your Mac, a Linux VPS, Railway or Docker. Your data stays in one SQLite file on it." },
  { title: "Connect the app", body: "Paste the one-time code the server prints. Each desktop signs its requests with its own key." },
  { title: "Say hi to Dino", body: "Sign in to the coding agents you use, then ask for something. Dino brings in the team." },
];

export function Start() {
  return (
    <section id="start" aria-labelledby="start-title" className="border-t border-hair bg-sunken px-5 py-24 sm:px-8 sm:py-28">
      <div className="mx-auto max-w-[1160px]">
        <div data-reveal className="mx-auto max-w-[640px] text-center">
          <h2 id="start-title" className="title-section">
            Get started
          </h2>
          <p className="lede mx-auto mt-5">Run the server on a machine you own, then connect the app to it.</p>
        </div>

        <div data-reveal className="mt-14 grid gap-4 lg:grid-cols-[minmax(0,0.8fr)_minmax(0,1.2fr)]">
          <Option icon="laptop" title="Mac app" badge="Coming soon">
            <p className="text-[15px] leading-[1.55] text-fg-muted">
              A native app for talking to your team. It isn&apos;t released yet; until then, you can build it from source.
            </p>
            <a
              href={REPO_URL}
              className="mt-5 inline-flex h-10 items-center gap-2 rounded-[10px] bg-tonal px-4 text-[14px] font-semibold transition-colors hover:bg-tonal-hover"
            >
              <GitHubMark className="size-4" />
              Build from source
            </a>
          </Option>

          <Option icon="server" title="Your own server" badge="Linux">
            <p className="text-[15px] leading-[1.55] text-fg-muted">Install it on a VPS with one command, then connect from the app.</p>
            <div className="mt-5 overflow-hidden rounded-[12px] bg-[#141414] text-[#F5F5F5]">
              <div className="flex items-center gap-3 border-b border-white/10 py-1.5 pr-1.5 pl-4">
                <span className="flex-1 text-[12px] text-white/55">Terminal</span>
                <Copy text={INSTALL} />
              </div>
              <pre className="px-4 py-3.5 font-mono text-[12.5px] leading-[1.7] break-all whitespace-pre-wrap">
                <code>
                  <span className="text-white/45">$ </span>
                  {INSTALL.replace(" | ", " \\\n    | ")}
                </code>
              </pre>
            </div>
          </Option>
        </div>

        <ol className="mt-12 grid gap-8 sm:grid-cols-3">
          {STEPS.map((step, i) => (
            <li key={step.title} data-reveal style={{ "--delay": `${i * 90}ms` } as CSSProperties}>
              <span className="flex size-8 items-center justify-center rounded-full bg-accent-surface text-[14px] font-semibold text-accent-text">
                {i + 1}
              </span>
              <p className="mt-4 text-[17px] font-semibold tracking-[-0.01em]">{step.title}</p>
              <p className="mt-1.5 text-[15px] leading-[1.55] text-fg-muted">{step.body}</p>
            </li>
          ))}
        </ol>
      </div>
    </section>
  );
}

function Option({ icon, title, badge, children }: { icon: IconName; title: string; badge: string; children: React.ReactNode }) {
  return (
    <div className="rounded-[20px] border border-hair bg-canvas p-6 sm:p-7">
      <div className="flex items-center gap-3">
        <Icon name={icon} size={20} className="text-icon" />
        <h3 className="flex-1 text-[17px] font-semibold tracking-[-0.01em]">{title}</h3>
        <span className="rounded-[6px] bg-accent-surface px-2 py-1 text-[12px] font-semibold text-accent-text">{badge}</span>
      </div>
      <div className="mt-3">{children}</div>
    </div>
  );
}

/** The team circling Dino on the closing band: two rings turning opposite ways. */
const RINGS: { size: number; reverse?: boolean; bots: { bot: BotId; angle: number; px: number }[] }[] = [
  { size: 270, bots: [{ bot: "anky", angle: 200, px: 52 }, { bot: "steg", angle: 20, px: 48 }] },
  { size: 410, reverse: true, bots: [{ bot: "cera", angle: 130, px: 46 }, { bot: "para", angle: 320, px: 50 }] },
];

/** The closing call: the Mac app is on its way. Always dark, so the page ends on one strong note. */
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
          Coming soon to your Mac.
        </h2>
        <p data-reveal className="mx-auto mt-5 max-w-[30rem] text-[1.0625rem] leading-[1.6] text-white/65" style={{ "--delay": "80ms" } as CSSProperties}>
          Follow along on GitHub to hear when the Mac app is out. Windows comes after that.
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

function Copy({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <button
      type="button"
      onClick={async () => {
        try {
          await navigator.clipboard.writeText(text);
          setCopied(true);
          window.setTimeout(() => setCopied(false), 1600);
        } catch {
          setCopied(false);
        }
      }}
      aria-label={copied ? "Copied" : "Copy the install command"}
      title={copied ? "Copied" : "Copy the install command"}
      className="flex size-7 items-center justify-center rounded-[6px] text-white/60 transition-colors hover:bg-white/10 hover:text-white"
    >
      <Icon name={copied ? "check" : "copy"} size={15} />
    </button>
  );
}
