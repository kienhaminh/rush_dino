"use client";

import { AnimatePresence, motion, useAnimate, type Variants } from "motion/react";
import Image from "next/image";
import { useEffect, useState } from "react";
import { CREW, Mark, type CrewName } from "./crew";
import { Soon } from "./soon";
import { EASE, Slide, SlideHeader } from "./slide";
import { useActiveSlide } from "./story-store";
import { useReducedMotion } from "./use-media";

type Agent = {
  id: CrewName;
  job: string;
  skills: string[];
  brief: string;
  x: number;
  y: number;
  trail: string;
};

const VW = 880;
const VH = 300;
const CARD_W = 230;
const EGG = { x: 830, y: 150 };

const AGENTS: Agent[] = [
  {
    id: "ptera",
    job: "Finds and checks sources",
    skills: ["web search", "notes"],
    brief: "looks things up and says how sure it is.",
    x: 400,
    y: 70,
    trail: "M 200 100 C 240 100, 245 70, 285 70",
  },
  {
    id: "bronto",
    job: "Breaks big jobs into steps",
    skills: ["workflows", "schedules"],
    brief: "turns a goal into steps and tracks what's left.",
    x: 400,
    y: 230,
    trail: "M 200 160 C 240 160, 245 230, 285 230",
  },
  {
    id: "para",
    job: "Drafts in your voice",
    skills: ["docs", "email"],
    brief: "writes first drafts in your style.",
    x: 660,
    y: 50,
    trail: "M 204 124 C 320 146, 540 146, 610 97",
  },
  {
    id: "anky",
    job: "Writes and fixes code",
    skills: ["Claude Code", "git"],
    brief: "changes code, runs the tests and explains why.",
    x: 660,
    y: 250,
    trail: "M 204 144 C 320 166, 540 168, 610 203",
  },
];

const pct = (x: number, y: number) => ({ left: `${(x / VW) * 100}%`, top: `${(y / VH) * 100}%` });

type Print = { x: number; y: number; a: number };

function prints(d: string): Print[] {
  const n = d.match(/-?\d+(\.\d+)?/g)!.map(Number);
  const [x0, y0, x1, y1, x2, y2, x3, y3] = n;
  const at = (t: number) => {
    const u = 1 - t;
    return [
      u * u * u * x0 + 3 * u * u * t * x1 + 3 * u * t * t * x2 + t * t * t * x3,
      u * u * u * y0 + 3 * u * u * t * y1 + 3 * u * t * t * y2 + t * t * t * y3,
    ];
  };
  const samples = Array.from({ length: 201 }, (_, i) => at(i / 200));
  const lengths = [0];
  for (let i = 1; i < samples.length; i++) {
    lengths.push(lengths[i - 1] + Math.hypot(samples[i][0] - samples[i - 1][0], samples[i][1] - samples[i - 1][1]));
  }
  const total = lengths[lengths.length - 1];
  const out: Print[] = [];
  for (let s = 10, k = 0; s < total - 14; s += 24, k++) {
    const i = lengths.findIndex((l) => l >= s);
    const [px, py] = samples[i];
    const [qx, qy] = samples[Math.min(i + 1, samples.length - 1)];
    const a = Math.atan2(qy - py, qx - px);
    const side = k % 2 ? 4 : -4;
    out.push({ x: px - Math.sin(a) * side, y: py + Math.cos(a) * side, a: (a * 180) / Math.PI });
  }
  return out;
}

const TRAILS = Object.fromEntries(AGENTS.map((a) => [a.id, prints(a.trail)]));

const arrive: Variants = {
  off: { opacity: 0, x: 32, transition: { duration: 0.15 } },
  on: (i: number) => ({ opacity: 1, x: 0, transition: { duration: 0.5, ease: EASE, delay: 0.15 + i * 0.08 } }),
};
const tracks: Variants = {
  off: { opacity: 0, transition: { duration: 0.15 } },
  on: (i: number) => ({ opacity: 1, transition: { duration: 0.4, delay: 0.45 + i * 0.08 } }),
};

export function Agents() {
  const active = useActiveSlide() === "agents";
  const reduced = useReducedMotion();
  const [selected, setSelected] = useState<CrewName | "new">("ptera");
  const [touched, setTouched] = useState(false);
  const [rex, nod] = useAnimate<HTMLSpanElement>();
  const [egg, wobble] = useAnimate<SVGSVGElement>();
  const agent = AGENTS.find((a) => a.id === selected);

  useEffect(() => {
    if (!active || touched || reduced) return;
    const id = window.setInterval(() => {
      setSelected((current) => AGENTS[(AGENTS.findIndex((a) => a.id === current) + 1) % AGENTS.length].id);
    }, 2600);
    return () => window.clearInterval(id);
  }, [active, touched, reduced]);

  useEffect(() => {
    if (reduced || !rex.current) return;
    nod(rex.current, { rotate: [-3, 0] }, { duration: 0.3, ease: EASE });
  }, [selected, reduced, nod, rex]);

  const choose = (id: CrewName | "new") => {
    setTouched(true);
    setSelected(id);
    if (id === "new" && !reduced && egg.current) wobble(egg.current, { rotate: [0, -4, 4, -4, 4, 0] }, { duration: 0.6 });
  };

  return (
    <Slide id="agents" label="Agents">
      <SlideHeader title="Rex leads. The herd works.">
        Each dinosaur has one job and its own skills. Use the ones it comes with, or hatch your own with instructions in
        plain words.
      </SlideHeader>

      <div className="relative mt-8 hidden max-w-[880px] sm:block short:mt-5" style={{ aspectRatio: `${VW} / ${VH}` }}>
        <svg viewBox={`0 0 ${VW} ${VH}`} className="absolute inset-0 h-full w-full overflow-visible" aria-hidden>
          {AGENTS.map((a, i) => {
            const lit = selected === a.id;
            return (
              <motion.g key={a.id} variants={tracks} custom={i}>
                {TRAILS[a.id].map((p, k) => (
                  <g
                    key={k}
                    transform={`translate(${p.x.toFixed(1)} ${p.y.toFixed(1)}) rotate(${p.a.toFixed(0)})`}
                    style={{
                      color: lit ? CREW[a.id].color : "transparent",
                      transition: "color 250ms ease",
                      transitionDelay: lit && !reduced ? `${k * 80}ms` : "0ms",
                    }}
                  >
                    <Foot kind={CREW[a.id].foot} />
                  </g>
                ))}
              </motion.g>
            );
          })}
        </svg>

        <div className="absolute top-0 left-0 flex w-[25%] flex-col items-center text-center">
          <span className="relative">
            <span
              aria-hidden
              className="absolute -inset-8 rounded-full"
              style={{ background: "radial-gradient(closest-side, var(--glow), transparent)" }}
            />
            <span ref={rex} className="relative block origin-bottom">
              <Image src="/mascot.png" alt="" width={180} height={180} className="bob size-[clamp(110px,15vw,170px)]" />
            </span>
          </span>
          <span className="headline mt-1 !text-[26px] text-fg">Rex</span>
          <span className="text-sm text-fg-muted">your assistant, the T. rex</span>
          <span className="mt-1 flex items-center gap-1.5 text-[12px] text-fg-subtle">
            Call it anything <Soon />
          </span>
        </div>

        {AGENTS.map((a, i) => (
          <motion.div
            key={a.id}
            variants={arrive}
            custom={i}
            className="absolute -translate-x-1/2 -translate-y-1/2"
            style={{ ...pct(a.x, a.y), width: `${(CARD_W / VW) * 100}%` }}
          >
            <DinoCard agent={a} selected={selected === a.id} dim={selected !== a.id} onSelect={() => choose(a.id)} />
          </motion.div>
        ))}

        <motion.button
          type="button"
          variants={arrive}
          custom={AGENTS.length}
          aria-pressed={selected === "new"}
          onClick={() => choose("new")}
          className="group absolute flex -translate-x-1/2 -translate-y-1/2 flex-col items-center"
          style={pct(EGG.x, EGG.y)}
        >
          <svg ref={egg} viewBox="0 0 56 68" className="h-[68px] w-[56px] overflow-visible" aria-hidden>
            <path
              d="M28 3C44 3 53 30 53 44C53 58 42 66 28 66C14 66 3 58 3 44C3 30 12 3 28 3Z"
              className="transition-colors duration-300"
              fill={selected === "new" ? "var(--accent-surface)" : "var(--surface)"}
              stroke={selected === "new" ? "var(--accent)" : "var(--line-strong)"}
              strokeWidth={1.5}
              strokeDasharray="4 4"
            />
            <path
              d="M28 32v14M21 39h14"
              stroke={selected === "new" ? "var(--accent)" : "var(--fg-muted)"}
              strokeWidth={2}
              strokeLinecap="round"
            />
          </svg>
          <span
            className={`mt-1.5 text-[12px] font-medium whitespace-nowrap transition-colors ${
              selected === "new" ? "text-accent-text" : "text-fg-muted group-hover:text-fg"
            }`}
          >
            Hire an agent
          </span>
        </motion.button>
      </div>

      <div className="mt-6 flex flex-col gap-2 sm:hidden">
        <div className="flex items-center gap-3">
          <Image src="/mascot.png" alt="" width={64} height={64} className="size-16 shrink-0" />
          <span>
            <span className="block font-semibold text-fg">Rex, your assistant</span>
            <span className="flex items-center gap-1.5 text-[12px] text-fg-subtle">
              Call it anything <Soon />
            </span>
          </span>
        </div>
        {AGENTS.map((a) => (
          <DinoCard key={a.id} agent={a} selected={selected === a.id} onSelect={() => choose(a.id)} compact />
        ))}
        <button
          type="button"
          aria-pressed={selected === "new"}
          onClick={() => choose("new")}
          className={`flex h-10 items-center justify-center gap-2 rounded-xl border border-dashed text-sm font-medium ${
            selected === "new" ? "border-accent text-accent-text" : "border-line-strong text-fg-muted"
          }`}
        >
          + Hire an agent
        </button>
      </div>

      <div className="mt-3 min-h-[4.5em] max-w-[880px] text-[15px] sm:mt-4 sm:min-h-[3em] sm:pl-[25%]">
        <AnimatePresence mode="wait" initial={false}>
          <motion.p
            key={selected}
            initial={{ opacity: 0, y: 4 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0, y: -4 }}
            transition={{ duration: 0.2, ease: EASE }}
            className="text-[15px] text-pretty text-fg-muted"
            aria-live="polite"
          >
            {agent ? (
              <>
                <span className="font-semibold text-fg">{CREW[agent.id].name}</span>, the{" "}
                {CREW[agent.id].species.toLowerCase()}, {agent.brief}
              </>
            ) : (
              "Name it, describe the job and pick its skills. It joins the herd."
            )}
          </motion.p>
        </AnimatePresence>
      </div>
    </Slide>
  );
}

function Foot({ kind }: { kind: "claw" | "round" | "broad" }) {
  if (kind === "claw")
    return (
      <g fill="none" stroke="currentColor" strokeWidth={1.6} strokeLinecap="round">
        <path d="M4 0L-4-3.5M4 0H-5M4 0L-4 3.5" />
        <circle cx={4.5} cy={0} r={1.4} fill="currentColor" stroke="none" />
      </g>
    );
  if (kind === "round")
    return (
      <g fill="currentColor">
        <ellipse cx={-2} cy={0} rx={3.2} ry={2.6} />
        <circle cx={2.8} cy={-2.6} r={1.3} />
        <circle cx={3.8} cy={0} r={1.3} />
        <circle cx={2.8} cy={2.6} r={1.3} />
      </g>
    );
  return (
    <g fill="currentColor">
      <ellipse cx={-1.5} cy={0} rx={4} ry={3.6} />
      <ellipse cx={3.6} cy={-3} rx={1.3} ry={1.1} />
      <ellipse cx={4.4} cy={0} rx={1.3} ry={1.1} />
      <ellipse cx={3.6} cy={3} rx={1.3} ry={1.1} />
    </g>
  );
}

function DinoCard({
  agent,
  selected,
  dim,
  onSelect,
  compact,
}: {
  agent: Agent;
  selected: boolean;
  dim?: boolean;
  onSelect: () => void;
  compact?: boolean;
}) {
  const { color, name, species } = CREW[agent.id];
  return (
    <button
      type="button"
      aria-pressed={selected}
      onClick={onSelect}
      className={`relative w-full overflow-hidden rounded-2xl border bg-surface p-3 text-left transition-[transform,box-shadow,border-color,opacity] duration-300 ${
        selected ? "-translate-y-1" : "hover:-translate-y-0.5"
      } ${dim ? "opacity-70 hover:opacity-100" : ""}`}
      style={{
        borderColor: selected ? color : "var(--line)",
        boxShadow: selected
          ? `0 0 0 4px color-mix(in srgb, ${color} 18%, transparent), 0 22px 44px -22px color-mix(in srgb, ${color} 70%, transparent)`
          : "var(--lift)",
      }}
    >
      <span aria-hidden className="absolute inset-y-0 left-0 w-1" style={{ background: color }} />
      <span className="flex items-center gap-2.5">
        <Mark name={agent.id} size={compact ? 28 : 32} />
        <span className="min-w-0">
          <span className="flex items-baseline gap-1.5">
            <span className="text-[15px] font-semibold text-fg">{name}</span>
            <span className="truncate text-[12px] text-fg-subtle">{species}</span>
          </span>
          <span className="block text-[13px] leading-snug text-fg-muted">{agent.job}</span>
        </span>
      </span>
      {!compact && (
        <span className="mt-2 flex gap-1 border-t border-line pt-2 text-[12px]">
          {agent.skills.map((skill) => (
            <span key={skill} className="rounded-md bg-fill px-1.5 py-0.5 whitespace-nowrap text-fg-muted">
              {skill}
            </span>
          ))}
        </span>
      )}
    </button>
  );
}
