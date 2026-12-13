"use client";

import { useEffect, useRef, useState, useSyncExternalStore, type CSSProperties } from "react";
import { Icon } from "./icons";
import { BOTS, HARNESS, HarnessLogo, type BotId, type Harness, type Presence } from "./team";

/* The hero's one scene, played on a loop: you ask, Dino splits the work, Anky and Cera fix the test,
   Para and Steg follow up, and the result comes back to you. With reduced motion it shows the last step. */

const STEPS = ["ask", "plan", "work", "back", "report", "after"] as const;
type Step = (typeof STEPS)[number];
const HOLD: Record<Step, number> = { ask: 1900, plan: 1400, work: 2900, back: 1400, report: 2300, after: 4200 };
const LAST = STEPS.length - 1;

type Helper = Exclude<BotId, "dino">;
type Beam = "idle" | "out" | "busy" | "back" | "done";

/** Who works when: the fix (Anky, Cera) first, the follow-ups (Para, Steg) once Dino has reported back. */
const WAVE: Record<Helper, 1 | 2> = { anky: 1, cera: 1, para: 2, steg: 2 };

const JOB: Record<Helper, { harness: Harness; busy: string; done: string; working: Presence }> = {
  anky: { harness: "claude", busy: "Finding the race", done: "Found the race", working: "writing" },
  cera: { harness: "codex", busy: "Running it 50 times", done: "50 of 50 passed", working: "reading" },
  para: { harness: "antigravity", busy: "Writing the changelog", done: "Changelog ready", working: "writing" },
  steg: { harness: "opencode", busy: "Telling Release crew", done: "Posted in Telegram", working: "writing" },
};

function beamOf(bot: Helper, step: Step): Beam {
  const at = STEPS.indexOf(step);
  if (WAVE[bot] === 1) return (["idle", "out", "busy", "back", "done", "done"] as const)[at];
  return (["idle", "idle", "idle", "idle", "out", "back"] as const)[at];
}

function presenceOf(bot: Helper, step: Step): Presence {
  const beam = beamOf(bot, step);
  if (beam === "busy" || (beam === "out" && WAVE[bot] === 2)) return JOB[bot].working;
  if (beam === "back" || beam === "done") return "done";
  return "rest";
}

const DINO: Record<Step, Presence> = { ask: "thinking", plan: "focused", work: "focused", back: "focused", report: "done", after: "done" };

/* Stage geometry (lg and up): a fixed 960 × 460 box, so the SVG beams and the HTML nodes share one coordinate space. */
const SPOT: Record<Helper, { x: number; y: number; size: number; float: string }> = {
  anky: { x: 112, y: 112, size: 104, float: "0s" },
  cera: { x: 132, y: 344, size: 92, float: "-2.2s" },
  para: { x: 848, y: 106, size: 96, float: "-4.1s" },
  steg: { x: 826, y: 342, size: 100, float: "-1.3s" },
};

const PATH: Record<Helper, string> = {
  anky: "M330 150 C 250 150, 240 112, 172 112",
  cera: "M330 312 C 262 312, 246 344, 186 344",
  para: "M630 150 C 710 150, 720 106, 790 106",
  steg: "M630 312 C 700 312, 714 342, 770 342",
};

const HELPERS: Helper[] = ["anky", "cera", "para", "steg"];

const REDUCED = "(prefers-reduced-motion: reduce)";

function subscribeReduced(onChange: () => void) {
  const query = matchMedia(REDUCED);
  query.addEventListener("change", onChange);
  return () => query.removeEventListener("change", onChange);
}

function useStep() {
  const root = useRef<HTMLDivElement>(null);
  const [at, setAt] = useState(0);
  const [loop, setLoop] = useState(0);
  const reduced = useSyncExternalStore(
    subscribeReduced,
    () => matchMedia(REDUCED).matches,
    () => false,
  );

  useEffect(() => {
    const node = root.current;
    if (!node || reduced) return;
    let i = 0;
    let timer: number | undefined;
    let playing = false;
    const tick = () => {
      i = (i + 1) % STEPS.length;
      setAt(i);
      if (i === 0) setLoop((n) => n + 1);
      timer = window.setTimeout(tick, HOLD[STEPS[i]]);
    };
    const io = new IntersectionObserver(
      ([entry]) => {
        if (entry.isIntersecting && !playing) {
          playing = true;
          timer = window.setTimeout(tick, HOLD[STEPS[i]]);
        } else if (!entry.isIntersecting && playing) {
          playing = false;
          window.clearTimeout(timer);
        }
      },
      { threshold: 0.25 },
    );
    io.observe(node);
    return () => {
      io.disconnect();
      window.clearTimeout(timer);
    };
  }, [reduced]);

  return { root, step: STEPS[reduced ? LAST : at], loop };
}

export function TeamStage() {
  const { root, step, loop } = useStep();

  return (
    <div ref={root} className="relative mt-12 sm:mt-14">
      <p className="sr-only">
        You ask Dino to fix a flaky checkout test. Dino hands the fix to Anky on Claude Code and the check to Cera on Codex, then
        reports back with pull request 512. Para writes the changelog and Steg tells the release group on Telegram.
      </p>

      {/* Wide screens: the team around the conversation, joined by beams. */}
      <div aria-hidden className="relative mx-auto hidden h-[460px] w-[960px] lg:block xl:[zoom:1.1]">
        <svg viewBox="0 0 960 460" width={960} height={460} className="absolute inset-0 overflow-visible" fill="none">
          {HELPERS.map((bot) => (
            <BeamLine key={bot} bot={bot} state={beamOf(bot, step)} />
          ))}
        </svg>

        {HELPERS.map((bot) => {
          const beam = beamOf(bot, step);
          return beam === "out" || beam === "back" ? (
            <span
              key={`${bot}-${step}-${loop}`}
              className={`pulse ${beam === "back" ? "pulse-back" : ""}`}
              style={{ offsetPath: `path("${PATH[bot]}")`, "--tone": BOTS[bot].color } as CSSProperties}
            />
          ) : null;
        })}

        {HELPERS.map((bot) => (
          <StageBot key={bot} bot={bot} step={step} />
        ))}

        <div className="absolute top-1/2 left-1/2 w-[392px] -translate-x-1/2 -translate-y-1/2">
          <Conversation key={loop} step={step} />
        </div>
      </div>

      {/* Phones and tablets: the conversation, with the team in a row underneath. */}
      <div aria-hidden className="mx-auto max-w-[400px] lg:hidden">
        <Conversation key={loop} step={step} />
        <ul className="mt-6 grid grid-cols-4 gap-2">
          {HELPERS.map((bot) => (
            <li key={bot} className="flex flex-col items-center gap-1.5">
              <Portrait bot={bot} presence={presenceOf(bot, step)} size={56} active={isBusy(bot, step)} />
              <span className="flex items-center gap-1 text-[12px] font-medium text-fg-muted">
                {BOTS[bot].name}
                <StateMark beam={beamOf(bot, step)} />
              </span>
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}

function isBusy(bot: Helper, step: Step) {
  const beam = beamOf(bot, step);
  return beam === "out" || beam === "busy";
}

function BeamLine({ bot, state }: { bot: Helper; state: Beam }) {
  const tone = BOTS[bot].color;
  return (
    <g>
      <path d={PATH[bot]} stroke="var(--beam-idle)" strokeWidth={1.5} strokeDasharray="2 6" strokeLinecap="round" />
      <path
        d={PATH[bot]}
        stroke={tone}
        strokeWidth={2}
        strokeLinecap="round"
        className={`beam beam-${state}`}
        style={{ "--tone": tone } as CSSProperties}
      />
    </g>
  );
}

function StageBot({ bot, step }: { bot: Helper; step: Step }) {
  const spot = SPOT[bot];
  const beam = beamOf(bot, step);
  const job = JOB[bot];
  return (
    <div className="absolute flex flex-col items-center" style={{ left: spot.x, top: spot.y - spot.size / 2, transform: "translateX(-50%)" }}>
      <span className="float" style={{ animationDelay: spot.float }}>
        <Portrait bot={bot} presence={presenceOf(bot, step)} size={spot.size} active={isBusy(bot, step)} />
      </span>
      <span className="mt-2 flex h-8 items-center gap-1.5 rounded-full border border-hair bg-[color-mix(in_srgb,var(--raised)_86%,transparent)] py-1 pr-3 pl-2 text-[12.5px] whitespace-nowrap shadow-control backdrop-blur-md">
        <HarnessLogo harness={job.harness} size={14} />
        <span className="font-semibold">{BOTS[bot].name}</span>
        <span className="text-fg-subtle">·</span>
        {beam === "busy" || (beam === "out" && WAVE[bot] === 2) ? (
          <span className="shimmer">{job.busy}</span>
        ) : beam === "back" || beam === "done" ? (
          <span className="flex items-center gap-1 text-fg-muted">
            <Icon name="check" size={13} className="text-success" />
            {job.done}
          </span>
        ) : (
          <span className="text-fg-subtle">{HARNESS[job.harness].name}</span>
        )}
      </span>
    </div>
  );
}

const ALL_PRESENCE: Presence[] = ["rest", "thinking", "reading", "writing", "focused", "done"];

/** Which portraits each bot needs, so every presence is loaded once and the change is a crossfade. */
const SHOWN: Record<BotId, Presence[]> = {
  dino: ["thinking", "focused", "done"],
  anky: ["rest", "writing", "done"],
  cera: ["rest", "reading", "done"],
  para: ["rest", "writing", "done"],
  steg: ["rest", "writing", "done"],
};

/** A bot's portrait that crossfades between presences; `active` adds a soft halo in the bot's colour. */
function Portrait({ bot, presence, size, active }: { bot: BotId; presence: Presence; size: number; active?: boolean }) {
  return (
    <span className="relative block" style={{ width: size, height: size }}>
      <span
        className={`halo absolute -inset-[22%] rounded-full transition-opacity duration-500 ${active ? "opacity-100" : "opacity-0"}`}
        style={{ "--tone": BOTS[bot].color } as CSSProperties}
      />
      {ALL_PRESENCE.filter((p) => SHOWN[bot].includes(p)).map((p) => (
        // eslint-disable-next-line @next/next/no-img-element -- small static portraits; next/image adds nothing here
        <img
          key={p}
          src={`/bots/${bot}-${p}.webp`}
          alt=""
          width={size}
          height={size}
          draggable={false}
          className={`absolute inset-0 size-full object-contain transition-opacity duration-500 select-none ${p === presence ? "opacity-100" : "opacity-0"}`}
        />
      ))}
    </span>
  );
}

function StateMark({ beam }: { beam: Beam }) {
  if (beam === "back" || beam === "done") return <Icon name="check" size={12} className="text-success" />;
  if (beam === "out" || beam === "busy") return <span className="size-1.5 animate-pulse rounded-full bg-accent" />;
  return null;
}

const AT = (step: Step) => STEPS.indexOf(step);

/** The chat with Dino, from the ask to the finished pull request. Space for every line is kept from the start. */
function Conversation({ step }: { step: Step }) {
  const at = AT(step);
  const reported = at >= AT("report");
  const status: Record<Step, string> = {
    ask: "Reading the test logs",
    plan: "Splitting the work",
    work: "Anky and Cera are on it",
    back: "Checking their results",
    report: "",
    after: "",
  };

  return (
    <div className="live-card relative rounded-[22px] bg-raised p-5 text-left shadow-float">
      <div className="flex items-center gap-2.5">
        <Portrait bot="dino" presence={DINO[step]} size={36} />
        <span className="flex-1">
          <span className="block text-[15px] font-semibold">Dino</span>
          <span className="block text-[12px] text-fg-subtle">Leads your team</span>
        </span>
        <span className="flex items-center gap-1.5 text-[12px] text-fg-subtle">
          <span className={`size-1.5 rounded-full ${reported ? "bg-success" : "animate-pulse bg-accent"}`} />
          {reported ? "Done" : "Working"}
        </span>
      </div>

      <p className="appear ml-auto mt-4 w-fit max-w-[86%] rounded-[16px] rounded-br-[6px] bg-user-bubble px-3.5 py-2 text-[14px] leading-snug text-on-user-bubble">
        Checkout tests fail one run in five. Can you fix it before Friday?
      </p>

      <div className="mt-3 min-h-[44px] text-[14px] leading-[1.5]">
        {reported ? (
          <p key="report" className="appear">
            Fixed. Anky found the race, and Cera ran the fix 50 times without a failure.
          </p>
        ) : (
          <p key={step} className="appear shimmer w-fit">
            {status[step]}
          </p>
        )}
      </div>

      <ul className="mt-3 space-y-2">
        <Task bot="anky" text="Find and fix the race" harness="claude" step={step} />
        <Task bot="cera" text="Run the fix 50 times" harness="codex" step={step} />
      </ul>

      <div
        className={`mt-4 flex items-center gap-2 rounded-[12px] bg-item px-3 py-2.5 text-[14px] transition-all duration-500 ease-out-soft ${reported ? "translate-y-0 opacity-100" : "translate-y-1.5 opacity-0"}`}
      >
        <Icon name="git-pull-request" size={16} className="text-success" />
        <span className="flex-1 font-medium">#512 Make retries wait on the clock</span>
        <span className="rounded-[6px] bg-success-surface px-1.5 py-0.5 text-[12px] font-semibold text-success">Ready</span>
      </div>
    </div>
  );
}

function Task({ bot, text, harness, step }: { bot: Helper; text: string; harness: Harness; step: Step }) {
  const beam = beamOf(bot, step);
  if (beam === "idle") {
    return (
      <li className="flex h-[22px] items-center gap-2.5">
        <span className="skeleton size-[22px] rounded-full" />
        <span className="skeleton h-2.5 rounded-full" style={{ width: bot === "anky" ? "46%" : "38%" }} />
      </li>
    );
  }
  return (
    <li className="appear flex h-[22px] items-center gap-2.5 text-[14px]" style={{ animationDelay: bot === "cera" ? "140ms" : "0ms" }}>
      <Portrait bot={bot} presence={presenceOf(bot, step)} size={22} />
      <span className="min-w-0 flex-1 truncate">{text}</span>
      <span className="flex shrink-0 items-center gap-1.5 text-[12px] text-fg-subtle">
        <HarnessLogo harness={harness} size={13} />
        {HARNESS[harness].name}
      </span>
      <span className="flex size-[15px] shrink-0 items-center justify-center">
        {beam === "back" || beam === "done" ? (
          <Icon name="check" size={15} className="text-success" />
        ) : beam === "busy" ? (
          <span className="spinner size-3.5" />
        ) : (
          <span className="size-3 rounded-full border-[1.5px] border-border-strong" />
        )}
      </span>
    </li>
  );
}
