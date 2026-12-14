"use client";

import { useState, type CSSProperties } from "react";
import { Icon } from "./icons";
import { REPO_URL } from "./links";

const INSTALL = "curl -fsSL https://raw.githubusercontent.com/kienhaminh/rush_dino/main/scripts/install.sh | sudo bash -s -- --server";
const SELF_HOST_URL = `${REPO_URL}#self-host-vps-railway-or-docker`;
const RAILWAY_URL = `${REPO_URL}/blob/main/deploy/railway/README.md`;

const STEPS = [
  {
    title: "Run the server",
    body: "One command on a Linux VPS, the Docker image on Railway, or the CLI on your Mac. It prints a one-time connect code when it starts.",
  },
  {
    title: "Connect the app",
    body: "In RushDino Desktop, choose Add server and paste the code. Each desktop registers its own key and signs every request with it.",
  },
  {
    title: "Sign in and say hi",
    body: "Sign in with your ChatGPT or Claude plan in Settings › Providers, then tell Dino what you need. Dino answers or hands it to the right bot.",
  },
];

export function How() {
  return (
    <section id="how" aria-labelledby="how-title" className="border-t border-hair bg-sunken px-5 py-24 sm:px-8 sm:py-32">
      <div className="mx-auto grid max-w-[1160px] items-center gap-14 lg:grid-cols-[minmax(0,0.9fr)_minmax(0,1.1fr)] lg:gap-20">
        <div data-reveal>
          <p className="text-[14px] font-semibold text-accent-text">How it works</p>
          <h2 id="how-title" className="title-section mt-3 max-w-[14ch]">
            Up and running in three steps.
          </h2>
          <ol className="mt-10 space-y-0">
            {STEPS.map((step, i) => (
              <li key={step.title} className="relative flex gap-4 pb-8 last:pb-0">
                {i < STEPS.length - 1 && <span aria-hidden className="absolute top-10 bottom-1 left-[17px] w-px bg-hair2" />}
                <span className="flex size-9 shrink-0 items-center justify-center rounded-full bg-accent text-[14px] font-semibold text-on-accent">
                  {i + 1}
                </span>
                <span className="pt-1">
                  <span className="block text-[17px] font-semibold tracking-[-0.01em]">{step.title}</span>
                  <span className="mt-1.5 block text-[15px] leading-[1.55] text-fg-muted">{step.body}</span>
                </span>
              </li>
            ))}
          </ol>
        </div>

        <div data-reveal style={{ "--delay": "120ms" } as CSSProperties}>
          <div className="relative">
            <div aria-hidden className="pointer-events-none absolute -inset-10 rounded-[40px] bg-[radial-gradient(closest-side,var(--glow),transparent)]" />
            <div className="relative overflow-hidden rounded-[22px] border border-white/10 bg-[#0E0E16] text-[#F5F5F5] shadow-[0_40px_100px_-40px_rgb(79_70_229/0.6)]">
              <div className="absolute inset-x-0 top-0 h-px bg-[linear-gradient(90deg,transparent,rgb(139_147_255/0.7),transparent)]" />
              <div className="flex items-center gap-3 border-b border-white/8 py-2 pr-2 pl-5">
                <Icon name="server" size={15} className="text-white/50" />
                <span className="flex-1 text-[13px] text-white/60">On your Linux server</span>
                <Copy text={INSTALL} />
              </div>
              <pre className="px-5 py-4 font-mono text-[13px] leading-[1.75] break-all whitespace-pre-wrap">
                <code>
                  <span className="text-white/40">$ </span>
                  {INSTALL.replace(" | ", " \\\n    | ")}
                  {"\n\n"}
                  <span className="text-[#46D898]">RushDino server is running!</span>
                  {"\n"}
                  <span className="text-white/55">Address: </span>https://203.0.113.7:28843
                  {"\n"}
                  <span className="text-white/55">Add server, then paste this one-time code (valid 15 minutes):</span>
                  {"\n    "}
                  <span className="rounded-[4px] bg-[#5B5BD6]/30 px-1 font-semibold text-[#C3C8FF]">rdc1-…</span>
                </code>
              </pre>
            </div>
          </div>
          <p className="mt-5 text-[14px] leading-[1.6] text-fg-muted">
            Prefer Docker or Railway? See the{" "}
            <a href={SELF_HOST_URL} className="font-medium text-accent-text underline-offset-4 hover:underline">
              self-host guide
            </a>{" "}
            and the{" "}
            <a href={RAILWAY_URL} className="font-medium text-accent-text underline-offset-4 hover:underline">
              Railway guide
            </a>
            .
          </p>
        </div>
      </div>
    </section>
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
      className="flex h-8 items-center gap-1.5 rounded-[8px] px-2.5 text-[12px] font-medium text-white/65 transition-colors hover:bg-white/10 hover:text-white"
    >
      <Icon name={copied ? "check" : "copy"} size={14} />
      {copied ? "Copied" : "Copy"}
    </button>
  );
}
