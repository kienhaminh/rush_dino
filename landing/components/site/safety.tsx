import type { CSSProperties } from "react";
import { Icon, type IconName } from "./icons";
import { BotAvatar } from "./team";

const POINTS: { icon: IconName; title: string; body: string }[] = [
  {
    icon: "shield-check",
    title: "A fence around every command",
    body: "Commands run in your system's sandbox, Seatbelt on macOS and Landlock on Linux. Connections go through a proxy that knows which sites each bot may use.",
  },
  {
    icon: "lock",
    title: "Your keys stay yours",
    body: "SSH keys, cloud credentials and browser profiles are out of reach. Pushes go through RushDino with your keys, and a bot that needs more asks once.",
  },
  {
    icon: "undo-2",
    title: "Undo any run",
    body: "RushDino saves a snapshot of the repository before a bot's first change, so you can roll the whole run back.",
  },
];

type Verdict = "allowed" | "blocked" | "asks";

/** What the fence decided for one bot's run, line by line. */
const LOG: { kind: "run" | "net"; text: string; verdict: Verdict; note: string }[] = [
  { kind: "run", text: "pnpm test --filter checkout", verdict: "allowed", note: "Allowed" },
  { kind: "run", text: "cat ~/.ssh/id_ed25519", verdict: "blocked", note: "Outside the fence" },
  { kind: "net", text: "registry.npmjs.org", verdict: "allowed", note: "Known site" },
  { kind: "net", text: "fixtures.example-cdn.dev", verdict: "asks", note: "Asks you" },
  { kind: "run", text: "git push origin fix/flaky-checkout", verdict: "allowed", note: "With your keys" },
];

const VERDICT: Record<Verdict, { icon: IconName; className: string }> = {
  allowed: { icon: "check", className: "bg-[#00BA69]/14 text-[#46D898]" },
  blocked: { icon: "x", className: "bg-[#FF6463]/14 text-[#FF8A89]" },
  asks: { icon: "hand", className: "bg-[#E28600]/16 text-[#F5B04D]" },
};

const STEP_MS = 520;

export function Safety() {
  return (
    <section id="safety" aria-labelledby="safety-title" className="relative overflow-hidden border-t border-hair px-5 py-24 sm:px-8 sm:py-32">
      <div className="mx-auto grid max-w-[1160px] items-center gap-14 lg:grid-cols-[minmax(0,0.9fr)_minmax(0,1.1fr)] lg:gap-20">
        <div data-reveal>
          <h2 id="safety-title" className="title-section max-w-[12ch]">
            Safe to leave running.
          </h2>
          <p className="lede mt-5 max-w-[30rem]">
            Bots work on your machine, so RushDino decides what they can touch. You set the limits once and get asked only when a
            bot needs more.
          </p>
          <ul className="mt-10 space-y-7">
            {POINTS.map((p) => (
              <li key={p.title} className="flex gap-4">
                <span className="flex size-10 shrink-0 items-center justify-center rounded-[12px] bg-accent-surface text-accent-text">
                  <Icon name={p.icon} size={20} />
                </span>
                <span>
                  <span className="block text-[17px] font-semibold tracking-[-0.01em]">{p.title}</span>
                  <span className="mt-1.5 block text-[15px] leading-[1.55] text-fg-muted">{p.body}</span>
                </span>
              </li>
            ))}
          </ul>
        </div>

        <FenceLog />
      </div>
    </section>
  );
}

/** One run seen through the fence: each command and connection with what RushDino decided. */
function FenceLog() {
  return (
    <figure data-reveal className="fence relative lg:mb-10">
      <figcaption className="sr-only">
        Anky&apos;s run on the fix branch: tests are allowed, reading an SSH key is blocked, a known package registry is allowed, an
        unknown site needs your approval, and the push goes out with your keys. The whole run can be undone.
      </figcaption>
      <div aria-hidden className="pointer-events-none absolute -inset-10 rounded-[40px] bg-[radial-gradient(closest-side,var(--glow),transparent)]" />

      <div aria-hidden className="relative overflow-hidden rounded-[22px] border border-white/10 bg-[#0E0E16] text-[#F5F5F5] shadow-[0_40px_100px_-40px_rgb(79_70_229/0.6)]">
        <div className="absolute inset-x-0 top-0 h-px bg-[linear-gradient(90deg,transparent,rgb(139_147_255/0.7),transparent)]" />
        <div className="flex items-center gap-2.5 border-b border-white/8 px-5 py-3.5">
          <BotAvatar bot="anky" presence="writing" size={24} />
          <span className="text-[14px] font-semibold">Anky</span>
          <span className="truncate font-mono text-[12px] text-white/45">fix/flaky-checkout</span>
          <span className="flex-1" />
          <span className="flex items-center gap-1.5 rounded-full bg-[#00BA69]/14 px-2.5 py-1 text-[12px] font-semibold text-[#46D898]">
            <Icon name="shield-check" size={13} />
            Fenced
          </span>
        </div>

        <ol className="space-y-1 px-3 py-3 font-mono text-[13px] sm:px-4">
          {LOG.map((line, i) => (
            <li
              key={line.text}
              className={`fence-line flex flex-wrap items-center gap-x-3 gap-y-1.5 rounded-[10px] px-2 py-2 sm:flex-nowrap ${line.verdict === "asks" ? "bg-white/[0.05]" : ""}`}
              style={{ "--i": i, "--step": `${STEP_MS}ms` } as CSSProperties}
            >
              <span className="flex min-w-0 flex-1 basis-full items-center gap-2.5 sm:basis-auto">
                <span className="w-3 shrink-0 text-white/35">{line.kind === "run" ? "$" : <Icon name="globe" size={13} />}</span>
                <span
                  className={`min-w-0 [overflow-wrap:anywhere] sm:truncate ${line.verdict === "blocked" ? "text-white/45 line-through decoration-white/30" : "text-white/85"}`}
                >
                  {line.text}
                </span>
              </span>
              <span
                className={`ml-5 flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 font-sans text-[12px] font-semibold sm:ml-0 ${VERDICT[line.verdict].className}`}
              >
                <Icon name={VERDICT[line.verdict].icon} size={12} strokeWidth={2.5} />
                {line.note}
              </span>
            </li>
          ))}
        </ol>

        <div
          className="fence-line flex items-center gap-3 border-t border-white/8 px-5 py-3.5 text-[13px]"
          style={{ "--i": LOG.length, "--step": `${STEP_MS}ms` } as CSSProperties}
        >
          <span className="flex items-center gap-1.5 rounded-[8px] bg-white/10 px-2.5 py-1.5 font-semibold">
            <Icon name="undo-2" size={14} />
            Undo run
          </span>
          <span className="text-white/50">Snapshot from 14:02</span>
        </div>
      </div>

      {/* The one decision that came to you. */}
      <div
        aria-hidden
        className="fence-line relative mx-auto -mt-5 w-[min(300px,100%)] rounded-[16px] bg-raised p-4 shadow-float lg:absolute lg:right-[-28px] lg:bottom-[-64px] lg:mt-0"
        style={{ "--i": 3.6, "--step": `${STEP_MS}ms` } as CSSProperties}
      >
        <p className="flex items-center gap-2 text-[13px] font-semibold">
          <BotAvatar bot="anky" size={22} waiting />
          Anky wants to reach a new site
        </p>
        <p className="mt-2 truncate font-mono text-[12.5px] text-fg-muted">fixtures.example-cdn.dev</p>
        <div className="mt-3 flex gap-2">
          <span className="flex-1 rounded-[8px] bg-accent py-1.5 text-center text-[13px] font-semibold text-on-accent">Allow once</span>
          <span className="flex-1 rounded-[8px] bg-tonal py-1.5 text-center text-[13px] font-semibold">Deny</span>
        </div>
      </div>
    </figure>
  );
}
