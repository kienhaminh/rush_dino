import type { CSSProperties, ReactNode } from "react";
import { Icon, type IconName } from "./icons";
import { BOTS, BotAvatar, Logo, type BotId } from "./team";

type Feature = {
  id: string;
  icon: IconName;
  kicker: string;
  title: string;
  body: string;
  points: string[];
  note?: string;
  label: string;
  glow: string;
  moment: ReactNode;
};

const FEATURES: Feature[] = [
  {
    id: "channels",
    icon: "message-circle",
    kicker: "Channels",
    title: "Connect your bots to Telegram",
    body: "Give each bot its own Telegram account. Add it to a group or message it directly, and it answers there for you, your team or your customers. Every chat also shows up in the desktop app, so you always see what your bots said.",
    points: [
      "One account per bot, with its own name and photo",
      "Answers in groups, topics and direct messages",
      "You approve each new chat before the bot replies",
    ],
    note: "Telegram today. Discord and other platforms are planned.",
    label: "Steg, a RushDino bot, connected to Telegram and answering in a group called Launch crew",
    glow: "rgb(42 171 238 / 0.16)",
    moment: <ChannelMoment />,
  },
  {
    id: "spaces",
    icon: "folder",
    kicker: "Spaces",
    title: "Work on files together in Spaces",
    body: "A Space is a project folder your bots work in, on your server or linked from your computer. Keep docs, designs, songs, videos and code there. Open any file and a chat about that file opens beside it, so you can ask a bot to change it and watch it happen.",
    points: [
      "Start a new Space, or link a folder you already have",
      "Every file gets its own chat with your bots",
      "Bots edit docs, canvases, songs and video projects, and save what they make",
    ],
    label: "A Space called Launch: its files on the left, and the chat about the open canvas on the right",
    glow: "rgb(255 137 110 / 0.14)",
    moment: <SpaceMoment />,
  },
  {
    id: "dreaming",
    icon: "moon-star",
    kicker: "Dreaming",
    title: "Gets better while you sleep",
    body: "Tell a bot how you like things done and it saves that right away. Overnight or while the team is idle, Dreaming reviews what happened and turns it into memory and guidance for one bot, one Space or the whole team.",
    points: [
      "Learns from your corrections, and never asks you to rate a reply",
      "Guidance that makes things worse is rolled back on its own",
      "Never wakes a sleeping bot or starts work by itself",
    ],
    label: "Last night's dream: three things learned for the team, a Space and one bot, and one guidance rolled back",
    glow: "rgb(172 123 232 / 0.18)",
    moment: <DreamMoment />,
  },
];

const MORE: { icon: IconName; title: string; body: string }[] = [
  { icon: "users", title: "Team rooms and a Board", body: "Dino hands out the work. Bots talk it through in team rooms and track every task on the Board." },
  { icon: "calendar-clock", title: "Routines and triggers", body: "Run a bot every morning or when something happens. Between runs it sleeps and spends nothing." },
  { icon: "plug", title: "Connectors", body: "Gmail, Google Drive, GitHub or any MCP server, signed in once and shared with the bots you choose." },
  { icon: "globe", title: "A real browser", body: "Bots browse in their own tab of your Chrome and ask before they visit a new site." },
];

export function Features() {
  return (
    <section id="features" aria-labelledby="features-title" className="border-t border-hair px-5 py-24 sm:px-8 sm:py-32">
      <div className="mx-auto max-w-[1160px]">
        <div data-reveal className="mx-auto max-w-[680px] text-center">
          <p className="text-[14px] font-semibold text-accent-text">What your bots can do</p>
          <h2 id="features-title" className="title-section mt-3">
            More than a chat window.
          </h2>
          <p className="lede mx-auto mt-5">
            Your bots meet people where they already talk, work on real files with you, and get better at your work on their
            own.
          </p>
        </div>

        <div className="mt-16 space-y-20 sm:space-y-28">
          {FEATURES.map((f, i) => (
            <article key={f.id} id={f.id} aria-labelledby={`${f.id}-title`} className="grid items-center gap-10 lg:grid-cols-2 lg:gap-16">
              <div data-reveal className={i % 2 === 1 ? "lg:order-2" : ""}>
                <p className="flex items-center gap-2 text-[14px] font-semibold text-accent-text">
                  <Icon name={f.icon} size={16} />
                  {f.kicker}
                </p>
                <h3 id={`${f.id}-title`} className="mt-3 text-[clamp(1.6rem,1.2rem+1.2vw,2.25rem)] leading-[1.12] font-[650] tracking-[-0.025em] text-balance">
                  {f.title}
                </h3>
                <p className="mt-4 text-[16px] leading-[1.6] text-fg-muted">{f.body}</p>
                <ul className="mt-6 space-y-2.5">
                  {f.points.map((point) => (
                    <li key={point} className="flex gap-2.5 text-[15px] leading-[1.5]">
                      <span className="mt-0.5 flex size-5 shrink-0 items-center justify-center rounded-full bg-accent-surface text-accent-text">
                        <Icon name="check" size={12} strokeWidth={2.5} />
                      </span>
                      {point}
                    </li>
                  ))}
                </ul>
                {f.note && <p className="mt-5 text-[13px] text-fg-subtle">{f.note}</p>}
              </div>

              <figure
                data-reveal
                style={{ "--delay": "120ms", "--feature-glow": f.glow } as CSSProperties}
                className={`spotlight relative flex min-h-[380px] items-center justify-center overflow-hidden rounded-[28px] bg-item px-5 py-10 sm:px-10 ${i % 2 === 1 ? "lg:order-1" : ""}`}
              >
                <figcaption className="sr-only">{f.label}</figcaption>
                <div aria-hidden className="pointer-events-none absolute inset-0 bg-[radial-gradient(ellipse_at_50%_40%,var(--feature-glow),transparent_70%)]" />
                <div aria-hidden className="relative flex w-full justify-center">
                  {f.moment}
                </div>
              </figure>
            </article>
          ))}
        </div>

        <ul className="mt-24 grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
          {MORE.map((m, i) => (
            <li key={m.title} data-reveal style={{ "--delay": `${i * 80}ms` } as CSSProperties} className="flex">
              <div className="spotlight flex-1 rounded-[20px] border border-hair bg-canvas p-6 transition-transform duration-300 ease-out-soft hover:-translate-y-1">
                <span className="flex size-10 items-center justify-center rounded-[12px] bg-accent-surface text-accent-text">
                  <Icon name={m.icon} size={20} />
                </span>
                <p className="mt-4 text-[16px] font-semibold tracking-[-0.01em]">{m.title}</p>
                <p className="mt-1.5 text-[14.5px] leading-[1.55] text-fg-muted">{m.body}</p>
              </div>
            </li>
          ))}
        </ul>
      </div>
    </section>
  );
}

function Panel({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={`w-full rounded-[18px] bg-raised shadow-float ${className ?? ""}`}>{children}</div>;
}

/** A bot connected to Telegram, answering in a group there. */
function ChannelMoment() {
  return (
    <div className="w-full max-w-[420px]">
      <div className="flex items-center gap-2 text-[12.5px]">
        <span className="flex shrink-0 items-center gap-2 rounded-full bg-raised py-1.5 pr-3 pl-1.5 shadow-control">
          <BotAvatar bot="steg" size={24} />
          <span>
            <span className="font-semibold">Steg</span>
            <span className="hidden text-fg-subtle sm:inline"> in RushDino</span>
          </span>
        </span>
        <span className="relative h-px min-w-3 flex-1">
          <span className="wire-x absolute inset-0" />
        </span>
        <span className="flex shrink-0 items-center gap-2 rounded-full bg-raised py-1.5 pr-3 pl-1.5 shadow-control">
          <Logo src="/logos/telegram-color.svg" size={24} />
          <span className="font-medium">@launch_steg_bot</span>
          <Icon name="check" size={13} strokeWidth={2.5} className="shrink-0 text-success" />
        </span>
      </div>

      <Panel className="mt-4 p-4 text-[13.5px]">
        <div className="flex items-center gap-2.5 border-b border-hair pb-3">
          <Logo src="/logos/telegram-color.svg" size={28} />
          <span className="flex-1">
            <span className="block font-semibold">Launch crew</span>
            <span className="block text-[12px] text-fg-subtle">Telegram group · 14 members</span>
          </span>
        </div>
        <div className="space-y-2.5 pt-3 leading-snug">
          <Person initial="M" name="Minh" text="Are we still launching Friday?" />
          <BotLine bot="steg" text="Yes, at 9:00 UTC. The changelog is pinned above." />
          <Person initial="L" name="Lan" text="@launch_steg_bot can you send the pricing sheet?" />
          <BotLine bot="steg">
            <span className="mt-1 inline-flex items-center gap-1.5 rounded-[8px] bg-item px-2 py-1 text-[12.5px]">
              <Icon name="file" size={13} className="text-icon" />
              pricing-v3.pdf
            </span>
          </BotLine>
        </div>
      </Panel>
    </div>
  );
}

function Person({ initial, name, text }: { initial: string; name: string; text: string }) {
  return (
    <p className="flex gap-2">
      <span className="flex size-6 shrink-0 items-center justify-center rounded-full bg-fill text-[11px] font-semibold text-fg-muted">{initial}</span>
      <span>
        <span className="block text-[12px] font-semibold text-fg-muted">{name}</span>
        {text}
      </span>
    </p>
  );
}

function BotLine({ bot, text, children }: { bot: BotId; text?: string; children?: ReactNode }) {
  const name = BOTS[bot].name;
  return (
    <p className="flex gap-2">
      <BotAvatar bot={bot} size={24} />
      <span>
        <span className="flex items-center gap-1.5 text-[12px] font-semibold">
          {name}
          <span className="rounded-[4px] bg-[#2AABEE]/15 px-1 text-[10.5px] font-semibold text-[#1C8CD0] dark:text-[#5BC0F5]">bot</span>
        </span>
        {text}
        {children}
      </span>
    </p>
  );
}

const FILES: { icon: IconName; name: string; open?: boolean }[] = [
  { icon: "file-text", name: "Launch plan.md" },
  { icon: "frame", name: "Landing.canvas", open: true },
  { icon: "music", name: "Jingle.song" },
  { icon: "clapperboard", name: "Teaser.rdvideo" },
  { icon: "file", name: "pricing-v3.pdf" },
  { icon: "image", name: "logo.png" },
];

/** A Space: its files on one side, and the chat about the open file on the other. */
function SpaceMoment() {
  return (
    <Panel className="max-w-[500px] overflow-hidden text-[13px]">
      <div className="flex items-center gap-2 border-b border-hair px-4 py-2.5 text-[12.5px]">
        <Icon name="folder" size={14} className="text-icon" />
        <span className="font-semibold">Launch</span>
        <span className="text-fg-subtle">·</span>
        <span className="text-fg-subtle">Space</span>
      </div>
      <div className="grid sm:grid-cols-[168px_1fr]">
        <div className="border-hair p-3 sm:border-r">
          <p className="px-1.5 pb-1.5 text-[11.5px] font-semibold text-fg-subtle">Files</p>
          <ul className="space-y-0.5">
            {FILES.map((f) => (
              <li
                key={f.name}
                className={`flex items-center gap-2 rounded-[8px] px-1.5 py-1.5 ${f.open ? "bg-accent-surface font-medium text-accent-text" : "text-fg"}`}
              >
                <Icon name={f.icon} size={14} className={f.open ? "" : "text-icon"} />
                <span className="truncate">{f.name}</span>
              </li>
            ))}
          </ul>
        </div>
        <div className="flex flex-col gap-2.5 border-t border-hair p-3 sm:border-t-0">
          <p className="flex items-center gap-1.5 text-[11.5px] font-semibold text-fg-subtle">
            <Icon name="messages-square" size={13} />
            Chat about Landing.canvas
          </p>
          <div className="flex h-[74px] flex-col justify-center rounded-[10px] bg-[linear-gradient(135deg,#4F46E5,#7B61FF_55%,#6584FF)] px-3.5 text-white">
            <span className="text-[9.5px] font-semibold tracking-[0.08em] text-white/70 uppercase">Hero frame</span>
            <span className="mt-0.5 text-[15px] leading-tight font-semibold">Launching Friday.</span>
          </div>
          <p className="ml-auto w-fit max-w-[92%] rounded-[12px] rounded-br-[4px] bg-user-bubble px-2.5 py-1.5 leading-snug text-on-user-bubble">
            Make the headline about Friday&apos;s launch.
          </p>
          <div className="flex items-end gap-2">
            <BotAvatar bot="anky" size={22} />
            <p className="rounded-[12px] rounded-bl-[4px] bg-item px-2.5 py-1.5 leading-snug">Done, the hero frame is updated.</p>
          </div>
        </div>
      </div>
    </Panel>
  );
}

const LEARNED: { scope: ReactNode; text: string }[] = [
  { scope: "Team", text: "Keep weekly updates under 200 words." },
  { scope: "Space · Launch", text: "Give every launch time in UTC." },
  {
    scope: (
      <span className="inline-flex items-center gap-1">
        <BotAvatar bot="para" size={13} />
        Para
      </span>
    ),
    text: "Cite two sources for every number.",
  },
];

/** Last night's dream: what the team learned from the week's conversations. */
function DreamMoment() {
  return (
    <Panel className="max-w-[420px] p-4 text-[13.5px]">
      <div className="flex items-center gap-2.5">
        <span className="flex size-9 items-center justify-center rounded-[10px] bg-[#1E1B4B] text-[#C3C8FF]">
          <Icon name="moon-star" size={18} />
        </span>
        <span className="flex-1">
          <span className="block font-semibold">Dreaming</span>
          <span className="block text-[12px] text-fg-subtle">Last night, 03:10 · while the team slept</span>
        </span>
      </div>
      <p className="mt-4 text-[12px] font-semibold text-fg-subtle">Learned</p>
      <ul className="mt-2 space-y-1.5">
        {LEARNED.map((l) => (
          <li key={l.text} className="flex items-start gap-2.5 rounded-[10px] bg-item px-2.5 py-2">
            <Icon name="sparkles" size={14} className="mt-0.5 shrink-0 text-accent-text" />
            <span className="flex-1 leading-snug">{l.text}</span>
            <span className="shrink-0 rounded-[6px] bg-raised px-1.5 py-0.5 text-[11.5px] text-fg-muted shadow-control">{l.scope}</span>
          </li>
        ))}
      </ul>
      <p className="mt-3 flex items-center gap-2 px-1 text-[12.5px] text-fg-muted">
        <Icon name="undo-2" size={14} className="shrink-0" />
        Rolled back one guidance that made replies longer
      </p>
      <p className="mt-3 border-t border-hair pt-3 text-[12px] text-fg-subtle">From what you said in chat this week. No ratings needed.</p>
    </Panel>
  );
}
