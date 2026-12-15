import type { ReactNode } from "react";
import { Icon, type IconName } from "./icons";
import { DownloadSoon, GitHubButton, GitHubMark, REPO_URL } from "./links";
import { BOTS, BotAvatar, HARNESS, HarnessLogo, type BotId, type Harness } from "./team";

export function Hero() {
  return (
    <section id="top" aria-labelledby="top-title" className="relative overflow-hidden">
      <Backdrop />
      <div className="relative mx-auto max-w-[1160px] px-5 pt-[120px] pb-24 text-center sm:px-8 sm:pt-[144px] sm:pb-28">
        <a
          href={REPO_URL}
          className="inline-flex items-center gap-2 rounded-full border border-hair2 bg-canvas py-1 pr-3 pl-2.5 text-[13px] font-medium text-fg-muted transition-colors hover:text-fg"
        >
          <GitHubMark className="size-3.5" />
          Open source · Self-hosted · MIT
          <Icon name="arrow-right" size={13} />
        </a>
        <h1 id="top-title" className="title-hero mx-auto mt-7">
          <span className="block">Your AI bots.</span>
          <span className="block">Your server.</span>
          <span className="text-gradient">Your subscription.</span>
        </h1>
        <p className="lede mx-auto mt-6 max-w-[42rem] text-[1.125rem]">
          RushDino runs a team of AI bots on a machine you own. They sign in with the ChatGPT or Claude plan you already pay
          for, so nothing bills you per token, and you shape each bot for the work you need.
        </p>
        <div className="mt-9 flex flex-wrap items-center justify-center gap-3">
          <GitHubButton />
          <DownloadSoon />
        </div>
        <p className="mt-5 text-[14px] text-fg-subtle">Runs on your Mac, a Linux VPS, Railway or Docker.</p>

        <Topology />
      </div>
    </section>
  );
}

/** Slow indigo light over a faint dot grid. */
function Backdrop() {
  return (
    <div aria-hidden className="pointer-events-none absolute inset-0 overflow-hidden">
      <div className="hero-grid absolute inset-x-0 top-0 h-[1100px]" />
      <div className="aurora aurora-a" />
      <div className="aurora aurora-b" />
      <div className="aurora aurora-c" />
    </div>
  );
}

const TEAM: BotId[] = ["dino", "anky", "cera", "para", "steg"];
const PLANS: Harness[] = ["chatgpt", "claudeai"];
const CLIS: Harness[] = ["claude", "codex", "opencode", "antigravity"];

/** What RushDino is, in one picture: the app you use, the server you own, the plan you already pay for. */
function Topology() {
  return (
    <figure className="mx-auto mt-16 max-w-[1080px] text-left sm:mt-20">
      <figcaption className="sr-only">
        The RushDino desktop app connects over HTTPS to a server you own, where Dino and your bots run and your data stays.
        The bots use your ChatGPT or Claude sign-in, or a coding CLI already signed in on that server.
      </figcaption>
      <div aria-hidden className="grid items-center gap-0 lg:grid-cols-[minmax(0,1fr)_56px_minmax(0,1.3fr)_56px_minmax(0,1fr)]">
        <Node icon="laptop" title="RushDino Desktop" sub="Where you talk to your bots">
          <div className="space-y-2 text-[13px] leading-snug">
            <p className="ml-auto w-fit max-w-[92%] rounded-[14px] rounded-br-[5px] bg-user-bubble px-3 py-2 text-on-user-bubble">
              Draft this week&apos;s update from my notes.
            </p>
            <div className="flex items-end gap-2">
              <BotAvatar bot="dino" presence="focused" size={22} />
              <p className="max-w-[88%] rounded-[14px] rounded-bl-[5px] bg-item px-3 py-2">On it. Para is pulling the numbers.</p>
            </div>
          </div>
          <Foot icon="lock">HTTPS, signed with this Mac&apos;s own key</Foot>
        </Node>

        <Wire />

        <Node icon="server" title="Your server" sub="Mac · Linux VPS · Railway · Docker" featured>
          <ul className="grid grid-cols-5 gap-1">
            {TEAM.map((bot) => (
              <li key={bot} className="flex flex-col items-center gap-1 text-center">
                <BotAvatar bot={bot} presence={bot === "dino" ? "done" : "rest"} size={bot === "dino" ? 52 : 44} className={bot === "dino" ? "" : "mt-2"} />
                <span className="text-[12.5px] font-semibold">{BOTS[bot].name}</span>
                <span className="-mt-1 text-[11.5px] text-fg-subtle">{BOTS[bot].about}</span>
              </li>
            ))}
          </ul>
          <Foot icon="database">Chats, memory and files stay in one SQLite file here</Foot>
        </Node>

        <Wire />

        <Node icon="key-round" title="Your subscription" sub="The plan you already pay for">
          <ul className="space-y-1.5 text-[13px]">
            {PLANS.map((h) => (
              <li key={h} className="flex items-center gap-2 rounded-[10px] bg-item px-2.5 py-2">
                <HarnessLogo harness={h} size={16} />
                <span className="flex-1 font-medium">{HARNESS[h].name}</span>
                <span className="flex items-center gap-1 text-[12px] text-success">
                  <Icon name="check" size={13} strokeWidth={2.5} />
                  Signed in
                </span>
              </li>
            ))}
          </ul>
          <p className="mt-3 text-[12px] text-fg-subtle">or a CLI signed in on the server</p>
          <ul className="mt-1.5 flex flex-wrap gap-x-3 gap-y-1.5 text-[12px] text-fg-muted">
            {CLIS.map((h) => (
              <li key={h} className="flex items-center gap-1.5">
                <HarnessLogo harness={h} size={13} />
                {HARNESS[h].name}
              </li>
            ))}
          </ul>
        </Node>
      </div>
    </figure>
  );
}

function Node({ icon, title, sub, featured, children }: { icon: IconName; title: string; sub: string; featured?: boolean; children: ReactNode }) {
  return (
    <div
      className={`relative mx-auto flex w-full max-w-[440px] flex-col self-stretch rounded-[22px] bg-raised p-5 shadow-float ${featured ? "live-card lg:scale-[1.04]" : ""}`}
    >
      <div className="flex items-center gap-3">
        <span
          className={`flex size-9 shrink-0 items-center justify-center rounded-[10px] ${featured ? "bg-accent text-on-accent" : "bg-accent-surface text-accent-text"}`}
        >
          <Icon name={icon} size={18} />
        </span>
        <span className="min-w-0">
          <span className="block text-[15px] font-semibold tracking-[-0.01em]">{title}</span>
          <span className="block truncate text-[12.5px] text-fg-subtle">{sub}</span>
        </span>
      </div>
      <div className="mt-4 flex flex-1 flex-col justify-between">{children}</div>
    </div>
  );
}

function Foot({ icon, children }: { icon: IconName; children: ReactNode }) {
  return (
    <p className="mt-4 flex items-center gap-2 border-t border-hair pt-3 text-[12px] text-fg-muted">
      <Icon name={icon} size={14} className="shrink-0 text-icon" />
      {children}
    </p>
  );
}

/** The wire between two parts: a dashed line with light moving along it. */
function Wire() {
  return (
    <span className="relative mx-auto flex h-10 w-px items-center justify-center lg:h-px lg:w-full">
      <span className="wire absolute inset-0" />
    </span>
  );
}
