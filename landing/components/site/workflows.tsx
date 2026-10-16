"use client";

import { AnimatePresence, motion } from "motion/react";
import { useEffect, useState } from "react";
import { AgentMark, CREW, crewLabel, type CrewName, type Status } from "./crew";
import { Decide, type Decision } from "./decide";
import { EASE, Slide, SlideHeader } from "./slide";
import { useActiveSlide } from "./story-store";
import { useReducedMotion } from "./use-media";

const GOAL = "Get the launch page ready for Friday.";
const VW = 880;
const VH = 230;
const WAITING = 5;
const DONE = 7;
const HOLD: Record<number, number> = { 0: 400, 1: 1300, 2: 1100, 3: 1500, 4: 700, 6: 1400, [DONE]: 4200 };

type Node = { id: string; label: string; agent: CrewName; x: number; y: number; w: number; shows: number };

const NODES: Node[] = [
  { id: "facts", label: "Gather facts", agent: "ptera", x: 140, y: 115, w: 196, shows: 1 },
  { id: "copy", label: "Write copy", agent: "para", x: 440, y: 62, w: 196, shows: 3 },
  { id: "list", label: "Checklist", agent: "bronto", x: 440, y: 168, w: 196, shows: 3 },
  { id: "site", label: "Update the site", agent: "anky", x: 738, y: 115, w: 252, shows: 4 },
];

const EDGES = [
  ["facts", "copy"],
  ["facts", "list"],
  ["copy", "site"],
  ["list", "site"],
] as const;

const byId = (id: string) => NODES.find((n) => n.id === id)!;
const link = (from: string, to: string) => {
  const a = byId(from);
  const b = byId(to);
  const x1 = a.x + a.w / 2;
  const x2 = b.x - b.w / 2;
  const mid = (x1 + x2) / 2;
  return `M ${x1} ${a.y} C ${mid} ${a.y}, ${mid} ${b.y}, ${x2} ${b.y}`;
};

function status(id: string, p: number, decision: Decision | null): Status {
  if (id === "facts") return p >= 3 ? "done" : p >= 1 ? "running" : "idle";
  if (id === "copy" || id === "list") return p >= 4 ? "done" : p >= 3 ? "running" : "idle";
  if (decision === "denied") return "denied";
  return p >= DONE ? "done" : p === 6 ? "running" : p === WAITING ? "waiting" : "idle";
}

function footer(p: number, decision: Decision | null) {
  if (decision === "denied") return "You said no, so the site wasn't touched.";
  if (p >= DONE) return "Done. The page is ready for Friday.";
  if (p === 6) return "You said go. Anky is updating the site with Claude Code.";
  if (p === WAITING) return "Dino asks before the site changes.";
  if (p === 4) return "Copy and checklist are ready. Next, the site.";
  if (p === 3) return "Ptera found two pages that still say 2025. Two steps added.";
  return "Rex started with one step: gather the facts.";
}

export function Workflows() {
  const active = useActiveSlide() === "workflows";
  return (
    <Slide id="workflows" label="Workflows">
      <SlideHeader title="The team plans as it goes.">
        Give RushDino a goal and it starts with a first step. As the team learns more, it adds the next steps, and it
        asks you when a choice is yours. You can pause a Workflow any time.
      </SlideHeader>
      <WorkflowCanvas running={active} />
    </Slide>
  );
}

function WorkflowCanvas({ running }: { running: boolean }) {
  const reduced = useReducedMotion();
  const [phase, setPhase] = useState(0);
  const [typed, setTyped] = useState(0);
  const [decision, setDecision] = useState<Decision | null>(null);
  const [paused, setPaused] = useState(false);
  const p = reduced && phase < WAITING ? WAITING : phase;
  const goal = reduced ? GOAL : GOAL.slice(0, typed);

  useEffect(() => {
    if (!running) {
      if (phase === 0 && typed === 0 && decision === null) return;
      const id = window.setTimeout(() => {
        setPhase(0);
        setTyped(0);
        setDecision(null);
      }, 900);
      return () => window.clearTimeout(id);
    }
    if (reduced || paused) return;
    if (phase === 0 && typed < GOAL.length) {
      const id = window.setTimeout(() => setTyped((n) => n + 1), typed === 0 ? 500 : 42);
      return () => window.clearTimeout(id);
    }
    const wait = decision === "denied" ? 4200 : HOLD[phase];
    if (wait === undefined) return;
    const id = window.setTimeout(() => {
      if (phase === DONE || decision === "denied") {
        setPhase(0);
        setTyped(0);
        setDecision(null);
      } else setPhase(phase + 1);
    }, wait);
    return () => window.clearTimeout(id);
  }, [running, reduced, paused, phase, typed, decision]);

  const decide = (d: Decision) => {
    setDecision(d);
    if (d === "approved") setPhase(reduced ? DONE : 6);
  };

  const version = p >= 4 ? 3 : p >= 3 ? 2 : 1;
  const found = p >= 2 && p < 4;
  const nodes = NODES.filter((n) => p >= n.shows);
  const edges = EDGES.filter(([, to]) => p >= byId(to).shows);
  const flowing = running && !reduced && !paused;
  const grow = reduced ? { duration: 0 } : { duration: 0.5, ease: EASE };
  const line = footer(p, decision);
  const tone =
    decision === "denied"
      ? "text-fg-muted"
      : p >= DONE
        ? "font-medium text-success"
        : p === WAITING
          ? "font-medium text-attention"
          : "text-fg-muted";

  return (
    <div className="mt-8 max-w-[880px] short:mt-5">
      <div className="relative overflow-hidden rounded-2xl border border-line bg-surface/70 shadow-lift">
        <div className="grid-paper absolute inset-0 opacity-60 [mask-image:radial-gradient(ellipse_at_center,black_40%,transparent_85%)]" />
        <div className="relative flex items-center justify-between gap-3 border-b border-line px-4 py-2.5 text-[13px]">
          <span className="flex min-w-0 items-center gap-2">
            <span className="flex size-6 shrink-0 items-center justify-center rounded-full bg-accent-surface text-[10px] font-semibold text-accent-text">
              You
            </span>
            <span className="min-w-0 truncate">
              <span className="font-semibold text-fg">{goal}</span>
              {!reduced && phase === 0 && (
                <span className="caret ml-0.5 inline-block h-[1em] w-[2px] translate-y-[0.15em] rounded-full bg-accent" />
              )}
              {p >= 1 && (
                <>
                  {" "}
                  <AnimatePresence mode="wait" initial={false}>
                    <motion.span
                      key={version}
                      initial={{ opacity: 0, y: 4 }}
                      animate={{ opacity: 1, y: 0 }}
                      exit={{ opacity: 0, y: -4 }}
                      className={`inline-block ${version > 1 ? "text-accent-text" : "text-fg-subtle"}`}
                    >
                      Workflow version {version}
                    </motion.span>
                  </AnimatePresence>
                </>
              )}
            </span>
          </span>
          <button
            type="button"
            aria-pressed={paused}
            onClick={() => setPaused((v) => !v)}
            className="flex h-8 shrink-0 items-center gap-1.5 rounded-lg border border-line-strong bg-surface px-3 font-medium text-fg transition-colors hover:bg-fill"
          >
            <svg viewBox="0 0 16 16" className="size-3.5" fill="currentColor" aria-hidden>
              {paused ? <path d="M4.5 2.8v10.4L13 8z" /> : <path d="M4 3h2.6v10H4zM9.4 3H12v10H9.4z" />}
            </svg>
            {paused ? "Resume" : "Pause"}
          </button>
        </div>

        <div className="relative hidden sm:block" style={{ aspectRatio: `${VW} / ${VH}` }}>
          <svg viewBox={`0 0 ${VW} ${VH}`} className="absolute inset-0 h-full w-full overflow-visible" aria-hidden>
            <AnimatePresence>
              {edges.map(([from, to]) => {
                const d = link(from, to);
                const done = status(from, p, decision) === "done";
                const into = status(to, p, decision);
                return (
                  <motion.g key={`${from}-${to}`} exit={{ opacity: 0, transition: { duration: 0.3 } }}>
                    <motion.path
                      d={d}
                      fill="none"
                      strokeLinecap="round"
                      initial={{ pathLength: 0 }}
                      animate={{ pathLength: 1 }}
                      transition={grow}
                      stroke={into === "waiting" ? "var(--attention-fill)" : done ? "var(--accent)" : "var(--line-strong)"}
                      strokeWidth={done ? 2 : 1.5}
                    />
                    {flowing && into === "running" && (
                      <circle r={3} fill="var(--accent)">
                        <animateMotion dur="1s" repeatCount="indefinite" path={d} />
                      </circle>
                    )}
                  </motion.g>
                );
              })}
            </AnimatePresence>
          </svg>
          <AnimatePresence>
            {nodes.map((n) => (
              <motion.div
                key={n.id}
                className="absolute"
                style={{ left: `${(n.x / VW) * 100}%`, top: `${(n.y / VH) * 100}%`, width: `${(n.w / VW) * 100}%` }}
                initial={{ opacity: 0, x: -14, scale: 0.94 }}
                animate={{ opacity: 1, x: 0, scale: 1 }}
                exit={{ opacity: 0, scale: 0.96, transition: { duration: 0.3 } }}
                transition={reduced ? { duration: 0 } : { duration: 0.4, ease: EASE, delay: n.shows > 1 ? 0.3 : 0.1 }}
              >
                <div className="-translate-x-1/2 -translate-y-1/2">
                  <NodeCard node={n} status={status(n.id, p, decision)} onDecide={decide} />
                </div>
              </motion.div>
            ))}
          </AnimatePresence>
          <AnimatePresence>
            {found && (
              <motion.div
                key="found"
                className="absolute -translate-x-1/2"
                style={{ left: `${(140 / VW) * 100}%`, top: `${(158 / VH) * 100}%` }}
                initial={{ opacity: 0, y: -6, scale: 0.94 }}
                animate={{ opacity: 1, y: 0, scale: 1 }}
                exit={{ opacity: 0, y: 4 }}
                transition={{ duration: 0.35, ease: EASE }}
              >
                <Discovery />
              </motion.div>
            )}
          </AnimatePresence>
          <AnimatePresence>
            {paused && (
              <motion.p
                key="paused"
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="absolute top-3 right-4 rounded-full border border-line-strong bg-surface px-3 py-1 text-[12.5px] font-medium text-fg-muted shadow-lift"
              >
                Paused. Nothing new starts until you resume.
              </motion.p>
            )}
          </AnimatePresence>
        </div>

        <ol className="relative flex min-h-[300px] flex-col gap-1.5 p-3 sm:hidden">
          <AnimatePresence initial={false}>
            {nodes.map((n) => (
              <motion.li
                key={n.id}
                className="flex flex-col gap-1.5"
                initial={{ opacity: 0, x: -12 }}
                animate={{ opacity: 1, x: 0 }}
                exit={{ opacity: 0 }}
                transition={{ duration: 0.35, ease: EASE }}
              >
                <NodeCard node={n} status={status(n.id, p, decision)} onDecide={decide} />
                {n.id === "facts" && found && <Discovery />}
              </motion.li>
            ))}
          </AnimatePresence>
        </ol>

        <div className="relative flex min-h-[62px] items-start gap-3 border-t border-line px-4 py-2.5 text-[13px] sm:min-h-0 sm:items-center">
          <span
            className={`shrink-0 rounded-md px-1.5 py-0.5 text-[12px] font-semibold ${
              version > 1 ? "bg-accent-surface text-accent-text" : "bg-fill text-fg-muted"
            }`}
          >
            Version {version}
          </span>
          <AnimatePresence mode="wait" initial={false}>
            <motion.span
              key={line}
              initial={{ opacity: 0, x: 8 }}
              animate={{ opacity: 1, x: 0 }}
              exit={{ opacity: 0, x: -8 }}
              transition={{ duration: 0.3, ease: EASE }}
              className={`min-w-0 sm:truncate ${tone}`}
              aria-live="polite"
            >
              {line}
            </motion.span>
          </AnimatePresence>
        </div>
      </div>
      <p className="mt-2 text-[13px] text-fg-subtle">Sample Workflow with 4 agents</p>
    </div>
  );
}

function Discovery() {
  return (
    <p
      className="flex w-max items-center gap-2 rounded-xl border bg-surface px-2.5 py-1.5 text-[12.5px] font-medium text-fg shadow-lift"
      style={{ borderColor: `color-mix(in srgb, ${CREW.ptera.color} 55%, transparent)` }}
    >
      <svg viewBox="0 0 16 16" className="size-3.5 shrink-0" fill="none" stroke={CREW.ptera.color} strokeWidth="1.6" strokeLinecap="round" aria-hidden>
        <circle cx="7" cy="7" r="4.2" />
        <path d="m10.2 10.2 3.3 3.3" />
      </svg>
      Found two pages that still say 2025
    </p>
  );
}

function NodeCard({ node, status, onDecide }: { node: Node; status: Status; onDecide: (d: Decision) => void }) {
  const tone =
    status === "waiting"
      ? "border-attention-fill bg-attention-surface shadow-[0_0_0_5px_color-mix(in_srgb,var(--attention-fill)_20%,transparent)]"
      : status === "running"
        ? "border-accent bg-surface shadow-[0_0_0_5px_var(--glow)]"
        : status === "denied"
          ? "border-danger/50 bg-danger-surface"
          : status === "idle"
            ? "border-dashed border-accent/70 bg-surface shadow-lift"
            : "border-line bg-surface shadow-lift";
  return (
    <div className={`rounded-xl border px-3 py-2.5 transition-[border-color,background-color,box-shadow] duration-500 ${tone}`}>
      <div className="flex items-center gap-2.5">
        <AgentMark name={node.agent} size={30} status={status} />
        <span className="min-w-0">
          <span className="block truncate text-[14px] leading-tight font-semibold text-fg">{node.label}</span>
          <span className="block truncate text-[12px] text-fg-muted">
            {node.id === "site" ? "Anky, with Claude Code" : crewLabel(node.agent)}
          </span>
        </span>
      </div>
      {status === "waiting" && (
        <div className="mt-2 flex items-center justify-between gap-2 border-t border-attention-fill/30 pt-2">
          <span className="text-[12px] font-semibold whitespace-nowrap text-attention">Asking you</span>
          <Decide onDecide={onDecide} />
        </div>
      )}
    </div>
  );
}
