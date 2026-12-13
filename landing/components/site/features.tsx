import type { CSSProperties, ReactNode } from "react";
import { Icon } from "./icons";
import { BotAvatar, HarnessLogo, Logo, type BotId } from "./team";

type Feature = { title: string; body: string; moment: ReactNode; label: string };

const FEATURES: Feature[] = [
  {
    title: "Message it like a teammate",
    body: "Ask in plain words, from the app or from Telegram. Dino reads up, makes a plan and brings in the right bots.",
    label: "You ask Dino to fix a flaky test; Dino says who will do what",
    moment: (
      <div className="w-full max-w-[300px] space-y-2 text-[13px] leading-snug">
        <p className="ml-auto w-fit max-w-[88%] rounded-[14px] bg-user-bubble px-3 py-2 text-on-user-bubble">
          Checkout tests fail one run in five. Can it be fixed by Friday?
        </p>
        <div className="flex items-end gap-2">
          <BotAvatar bot="dino" presence="focused" size={24} />
          <p className="max-w-[86%] rounded-[14px] bg-raised px-3 py-2 shadow-control">On it. Anky traces the test and Cera reviews the fix.</p>
        </div>
      </div>
    ),
  },
  {
    title: "Bots work side by side",
    body: "Each bot runs on the coding agent you pick. They split the work and talk it through in a team room.",
    label: "A team room: Anky on Claude Code is done, Cera on Codex is working",
    moment: (
      <Card>
        <p className="text-[13px] font-semibold">Flaky checkout test</p>
        <p className="mt-0.5 text-[12px] text-accent-text">Working · 1 of 2 tasks done</p>
        <ul className="mt-3 space-y-2 text-[13px]">
          <Row bot="anky" text="Find the race" tail={<HarnessLogo harness="claude" size={12} />} state="Done" />
          <Row bot="cera" text="Review the fix" tail={<HarnessLogo harness="codex" size={12} />} state="Working" />
        </ul>
      </Card>
    ),
  },
  {
    title: "You make the calls",
    body: "The team settles what it can on its own. When a choice is yours, Dino asks one clear question.",
    label: "Dino asks which of two fixes should go in",
    moment: (
      <Card>
        <p className="text-[13px] text-fg-muted">Which fix should go in?</p>
        <ul className="mt-2 space-y-1.5 text-[13px]">
          <li className="flex items-center gap-2">
            <span className="size-3.5 rounded-full border border-border-strong" />
            Fake the clock in the test
          </li>
          <li className="flex items-center gap-2">
            <span className="flex size-3.5 items-center justify-center rounded-full bg-accent">
              <span className="size-1.5 rounded-full bg-on-accent" />
            </span>
            Make retries wait on the clock
          </li>
        </ul>
        <div className="mt-3 flex justify-end">
          <span className="rounded-[7px] bg-accent px-2.5 py-1 text-[12px] font-semibold text-on-accent">Send answer</span>
        </div>
      </Card>
    ),
  },
  {
    title: "It remembers how you work",
    body: "Say how you like things done once. While the team is idle, Dreaming keeps what's worth keeping.",
    label: "A note saved to memory overnight",
    moment: (
      <Card>
        <p className="flex items-center gap-1.5 text-[12px] font-medium text-accent-text">
          <Icon name="sparkles" size={13} />
          Saved to memory
        </p>
        <p className="mt-2 text-[14px] leading-snug font-medium">Run a flaky test 50 times before calling it fixed.</p>
        <p className="mt-2 flex items-center gap-1.5 text-[12px] text-fg-subtle">
          <BotAvatar bot="anky" size={16} />
          For Anky · from Tuesday&apos;s work · 03:10
        </p>
      </Card>
    ),
  },
  {
    title: "It joins your team's chats",
    body: "Give a bot its own Telegram account. It answers in groups and DMs and keeps what each chat decided.",
    label: "In a Telegram group, Steg answers whether the release is still on",
    moment: (
      <Card>
        <p className="flex items-center gap-2 text-[13px] font-semibold">
          <Logo src="/logos/telegram-color.svg" size={16} />
          Release crew
        </p>
        <div className="mt-3 space-y-2 text-[13px] leading-snug">
          <p className="flex gap-2">
            <span className="flex size-5 shrink-0 items-center justify-center rounded-full bg-fill text-[10px] font-semibold text-fg-muted">M</span>
            Are we still shipping Friday?
          </p>
          <p className="flex gap-2">
            <BotAvatar bot="steg" size={20} />
            Yes. The fix is in review as #512.
          </p>
        </div>
      </Card>
    ),
  },
  {
    title: "Every task in one place",
    body: "Bots create and move their own tasks on the Board, so you always see who is doing what.",
    label: "Three tasks on the Board, one per column",
    moment: (
      <div className="grid w-full max-w-[320px] grid-cols-3 gap-2 text-[12px]">
        <Task column="In progress" title="Write the changelog" bot="para" />
        <Task column="Review" title="#512 Retries" bot="cera" />
        <Task column="Done" title="Fix the flaky test" bot="anky" />
      </div>
    ),
  },
];

export function Features() {
  return (
    <section id="features" aria-labelledby="features-title" className="px-5 py-24 sm:px-8 sm:py-28">
      <div className="mx-auto max-w-[1160px]">
        <div data-reveal className="mx-auto max-w-[640px] text-center">
          <h2 id="features-title" className="title-section">
            Everything you&apos;d want in a team.
          </h2>
          <p className="lede mx-auto mt-5">
            Each bot has its own job, its own coding agent and its own memory. Dino keeps them on what you asked for.
          </p>
        </div>
        <ul className="mt-14 grid gap-4 md:grid-cols-2 lg:grid-cols-3">
          {FEATURES.map((f, i) => (
            <li key={f.title} data-reveal style={{ "--delay": `${(i % 3) * 90}ms` } as CSSProperties} className="flex">
              <div className="spotlight flex flex-1 flex-col rounded-[20px] bg-item p-2 transition-transform duration-300 ease-out-soft hover:-translate-y-1">
                <figure className="flex h-[188px] items-center justify-center rounded-[14px] px-5">
                  <figcaption className="sr-only">{f.label}</figcaption>
                  {f.moment}
                </figure>
                <div className="px-4 pt-2 pb-5">
                  <h3 className="text-[17px] font-semibold tracking-[-0.01em]">{f.title}</h3>
                  <p className="mt-1.5 text-[15px] leading-[1.55] text-fg-muted">{f.body}</p>
                </div>
              </div>
            </li>
          ))}
        </ul>
      </div>
    </section>
  );
}

function Card({ children }: { children: ReactNode }) {
  return <div className="w-full max-w-[280px] rounded-[14px] bg-raised px-4 py-3.5 shadow-control">{children}</div>;
}

function Row({ bot, text, tail, state }: { bot: BotId; text: string; tail: ReactNode; state: "Done" | "Working" }) {
  return (
    <li className="flex items-center gap-2">
      <BotAvatar bot={bot} size={18} />
      <span className="min-w-0 flex-1 truncate">{text}</span>
      {tail}
      <span className={`w-[50px] text-right text-[12px] ${state === "Done" ? "text-fg-subtle" : "text-accent-text"}`}>{state}</span>
    </li>
  );
}

function Task({ column, title, bot }: { column: string; title: string; bot: BotId }) {
  return (
    <div className="min-w-0">
      <p className="truncate px-0.5 pb-1.5 font-medium text-fg-muted">{column}</p>
      <div className="rounded-[10px] bg-raised px-2.5 py-2 shadow-control">
        <p className="leading-snug">{title}</p>
        <BotAvatar bot={bot} size={16} className="mt-1.5" />
      </div>
    </div>
  );
}
