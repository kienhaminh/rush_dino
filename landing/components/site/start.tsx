"use client";

import Image from "next/image";
import { useState } from "react";
import { Icon, type IconName } from "./icons";
import { DownloadSoon, GitHubButton, GitHubMark, LICENSE_URL, RELEASES_URL, REPO_URL } from "./links";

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
        <div className="mx-auto max-w-[640px] text-center">
          <h2 id="start-title" className="title-section">
            Get started
          </h2>
          <p className="lede mx-auto mt-5">Run the server on a machine you own, then connect the app to it.</p>
        </div>

        <div className="mt-14 grid gap-4 lg:grid-cols-[minmax(0,0.8fr)_minmax(0,1.2fr)]">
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
            <li key={step.title}>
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

/** The closing call: the Mac app is on its way. */
export function Closing() {
  return (
    <section id="download" aria-labelledby="download-title" className="relative overflow-hidden border-t border-hair px-5 py-24 text-center sm:px-8 sm:py-32">
      <div aria-hidden className="pointer-events-none absolute top-1/2 left-1/2 h-[620px] w-[900px] -translate-x-1/2 -translate-y-1/2 rounded-full bg-[radial-gradient(closest-side,var(--glow),transparent)]" />
      <div className="relative mx-auto max-w-[640px]">
        {/* eslint-disable-next-line @next/next/no-img-element -- a static portrait rendered by the app's avatar renderer */}
        <img src="/bots/dino-hello.webp" alt="" width={136} height={136} className="float mx-auto size-[136px]" draggable={false} />
        <h2 id="download-title" className="title-section mt-6">
          Coming soon to your Mac.
        </h2>
        <p className="lede mx-auto mt-5 max-w-[30rem]">
          Follow along on GitHub to hear when the Mac app is out. Windows comes after that.
        </p>
        <div className="mt-9 flex flex-wrap items-center justify-center gap-3">
          <GitHubButton />
          <DownloadSoon />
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
