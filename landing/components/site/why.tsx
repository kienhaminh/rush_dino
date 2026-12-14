import type { CSSProperties, ReactNode } from "react";
import { Icon, type IconName } from "./icons";
import { GitHubMark } from "./links";
import { BOTS, BotAvatar, HARNESS, HarnessLogo, Logo, type BotId, type Harness } from "./team";

type Pillar = { icon: IconName; kicker: string; title: string; body: string; moment: ReactNode; label: string };

const PILLARS: Pillar[] = [
  {
    icon: "server",
    kicker: "Self-hosted",
    title: "Runs on a machine you own",
    body: "Install the server on your Mac, a Linux VPS, Railway or Docker. Chats, memory and files stay on it, and only desktops you register can connect.",
    label: "Four places to run the server, with your data kept on it",
    moment: (
      <div className="w-full max-w-[300px]">
        <ul className="grid grid-cols-2 gap-2 text-[13px]">
          <Host icon="laptop" name="Your Mac" />
          <Host icon="server" name="Linux VPS" />
          <Host icon="cloud" name="Railway" />
          <Host icon="container" name="Docker" />
        </ul>
        <p className="mt-3 flex items-center justify-center gap-1.5 text-[12px] text-fg-subtle">
          <Icon name="lock" size={13} />
          Everything is stored on it
        </p>
      </div>
    ),
  },
  {
    icon: "key-round",
    kicker: "Your subscription",
    title: "Runs on your existing plan",
    body: "Sign in with ChatGPT or Claude, or reuse Claude Code, Codex, OpenCode or Antigravity signed in on the server. Add an OpenRouter or Vercel AI Gateway key only if you want more models.",
    label: "ChatGPT and Claude signed in, with an optional API key",
    moment: (
      <div className="w-full max-w-[300px] rounded-[14px] bg-raised p-2 text-[13px] shadow-control">
        <Plan harness="chatgpt" left={62} />
        <Plan harness="claudeai" left={84} />
        <div className="flex items-center gap-2.5 rounded-[10px] px-2.5 py-2 text-fg-subtle">
          <span className="flex size-4 items-center justify-center">
            <Icon name="plus" size={14} />
          </span>
          <span className="flex-1">API key</span>
          <span className="text-[12px]">Optional</span>
        </div>
      </div>
    ),
  },
  {
    icon: "users",
    kicker: "Flexible",
    title: "Shaped for the work you need",
    body: "Add as many bots as you like, each with its own role, model and memory. They work in chat and on your files, run on a schedule, answer on Telegram and use Gmail, Drive or GitHub.",
    label: "Three bots with their own jobs and models, and room for more",
    moment: (
      <ul className="w-full max-w-[300px] space-y-1.5 text-[13px]">
        <Bot bot="dino" job="Leads the team" harness="chatgpt" />
        <Bot bot="para" job="Morning research" harness="claudeai" icon="calendar-clock" />
        <Bot bot="steg" job="Answers on Telegram" harness="opencode" logo="/logos/telegram-color.svg" />
        <li className="flex items-center justify-center gap-1.5 rounded-[10px] border border-dashed border-border-strong py-1.5 text-[12px] text-fg-subtle">
          <Icon name="plus" size={13} />
          Add a bot
        </li>
      </ul>
    ),
  },
];

const MORE: { icon: IconName | "github"; title: string; body: string }[] = [
  {
    icon: "shield-check",
    title: "Safe to leave running",
    body: "Bot commands run in your system's sandbox, away from your keys, and ask you when they need more. Spend limits and auto-pause keep runs in check.",
  },
  {
    icon: "laptop",
    title: "Reach it from anywhere",
    body: "Connect the desktop app from any computer over HTTPS, with Tailscale if you like, or message your bots on Telegram when you're out.",
  },
  {
    icon: "github",
    title: "Open source, MIT",
    body: "Read every line, run it wherever you like and change what you need. No account with us required.",
  },
];

export function Why() {
  return (
    <section id="why" aria-labelledby="why-title" className="px-5 py-24 sm:px-8 sm:py-32">
      <div className="mx-auto max-w-[1160px]">
        <div data-reveal className="mx-auto max-w-[680px] text-center">
          <p className="text-[14px] font-semibold text-accent-text">Why RushDino</p>
          <h2 id="why-title" className="title-section mt-3">
            AI bots you own, not rent.
          </h2>
          <p className="lede mx-auto mt-5">
            Keep the bots, the data and the bill on your side. RushDino gives you a team that lives on your server and runs on
            your subscription.
          </p>
        </div>

        <ul className="mt-14 grid gap-4 lg:grid-cols-3">
          {PILLARS.map((p, i) => (
            <li key={p.kicker} data-reveal style={{ "--delay": `${i * 90}ms` } as CSSProperties} className="flex">
              <div className="spotlight flex flex-1 flex-col rounded-[22px] bg-item p-2 transition-transform duration-300 ease-out-soft hover:-translate-y-1">
                <figure className="flex h-[230px] items-center justify-center rounded-[16px] px-5">
                  <figcaption className="sr-only">{p.label}</figcaption>
                  <div aria-hidden className="flex w-full justify-center">
                    {p.moment}
                  </div>
                </figure>
                <div className="px-4 pt-1 pb-6">
                  <p className="flex items-center gap-2 text-[13px] font-semibold text-accent-text">
                    <Icon name={p.icon} size={15} />
                    {p.kicker}
                  </p>
                  <h3 className="mt-2 text-[19px] font-semibold tracking-[-0.015em]">{p.title}</h3>
                  <p className="mt-2 text-[15px] leading-[1.55] text-fg-muted">{p.body}</p>
                </div>
              </div>
            </li>
          ))}
        </ul>

        <ul className="mt-12 grid gap-8 sm:grid-cols-3">
          {MORE.map((m, i) => (
            <li key={m.title} data-reveal style={{ "--delay": `${i * 90}ms` } as CSSProperties} className="flex gap-4">
              <span className="flex size-10 shrink-0 items-center justify-center rounded-[12px] bg-accent-surface text-accent-text">
                {m.icon === "github" ? <GitHubMark className="size-5" /> : <Icon name={m.icon} size={20} />}
              </span>
              <span>
                <span className="block text-[16px] font-semibold tracking-[-0.01em]">{m.title}</span>
                <span className="mt-1.5 block text-[14.5px] leading-[1.55] text-fg-muted">{m.body}</span>
              </span>
            </li>
          ))}
        </ul>
      </div>
    </section>
  );
}

function Host({ icon, name }: { icon: IconName; name: string }) {
  return (
    <li className="flex items-center gap-2 rounded-[12px] bg-raised px-3 py-2.5 shadow-control">
      <Icon name={icon} size={16} className="text-icon" />
      <span className="font-medium">{name}</span>
    </li>
  );
}

/** A signed-in plan with how much of this week's allowance is left, as the app's quota ring shows it. */
function Plan({ harness, left }: { harness: Harness; left: number }) {
  const r = 7;
  const c = 2 * Math.PI * r;
  return (
    <div className="flex items-center gap-2.5 rounded-[10px] px-2.5 py-2">
      <HarnessLogo harness={harness} size={16} />
      <span className="flex-1 font-medium">{HARNESS[harness].name}</span>
      <span className="text-[12px] text-fg-subtle">{left}% left</span>
      <svg viewBox="0 0 18 18" width={18} height={18} className="-rotate-90">
        <circle cx={9} cy={9} r={r} fill="none" stroke="var(--fill)" strokeWidth={2.5} />
        <circle cx={9} cy={9} r={r} fill="none" stroke="var(--success)" strokeWidth={2.5} strokeDasharray={`${(c * left) / 100} ${c}`} strokeLinecap="round" />
      </svg>
    </div>
  );
}

function Bot({ bot, job, harness, icon, logo }: { bot: BotId; job: string; harness: Harness; icon?: IconName; logo?: string }) {
  return (
    <li className="flex items-center gap-2.5 rounded-[12px] bg-raised px-2.5 py-2 shadow-control">
      <BotAvatar bot={bot} size={26} />
      <span className="min-w-0 flex-1">
        <span className="block font-semibold leading-tight">{BOTS[bot].name}</span>
        <span className="flex items-center gap-1 text-[12px] leading-tight text-fg-subtle">
          {icon && <Icon name={icon} size={12} />}
          {logo && <Logo src={logo} size={12} />}
          {job}
        </span>
      </span>
      <span className="flex shrink-0 items-center gap-1 rounded-[6px] bg-item px-1.5 py-0.5 text-[11.5px] text-fg-muted">
        <HarnessLogo harness={harness} size={11} />
        {HARNESS[harness].name}
      </span>
    </li>
  );
}
