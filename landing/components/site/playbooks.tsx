"use client";

import { AnimatePresence, motion, type Variants } from "motion/react";
import { useEffect, useState, type ReactNode } from "react";
import { AgentMark, Mark, type CrewName, type Status } from "./crew";
import { Decide } from "./decide";
import { EASE, Slide, SlideHeader } from "./slide";
import { useActiveSlide } from "./story-store";
import { useReducedMotion } from "./use-media";

type Decision = "approved" | "denied" | null;
type Stage = { kind: "stage"; id: string; n: number; name: string; span: [number, number] };
type Gate = { kind: "gate"; id: string; name: string; at: number; you?: boolean };
type Step = { stage: string; label: string; agent: CrewName; span: [number, number]; fails?: boolean };

const DOT_Y = 20;
const WAITING = 9;
const DONE = 11;
const HOLD: Record<number, number> = { 0: 1600, 5: 1100, [DONE]: 5200 };

const ROWS: (Stage | Gate)[] = [
  { kind: "stage", id: "collect", n: 1, name: "Collect the changes", span: [1, 3] },
  { kind: "stage", id: "write", n: 2, name: "Write release notes", span: [3, 5] },
  { kind: "gate", id: "cover", name: "Notes cover every change", at: 5 },
  { kind: "stage", id: "test", n: 3, name: "Run the tests", span: [6, 9] },
  { kind: "gate", id: "ok", name: "Your OK before posting", at: WAITING, you: true },
  { kind: "stage", id: "post", n: 4, name: "Post the notes", span: [10, 11] },
];

const STEPS: Step[] = [
  { stage: "collect", label: "Read merged changes", agent: "ptera", span: [1, 2] },
  { stage: "collect", label: "Group by feature", agent: "bronto", span: [2, 3] },
  { stage: "write", label: "Draft the notes", agent: "para", span: [3, 4] },
  { stage: "write", label: "Add screenshots", agent: "para", span: [4, 5] },
  { stage: "test", label: "Run tests", agent: "anky", span: [6, 7], fails: true },
  { stage: "test", label: "Fix a flaky test", agent: "anky", span: [7, 8] },
  { stage: "test", label: "Run tests again", agent: "anky", span: [8, 9] },
  { stage: "post", label: "Post to the blog", agent: "para", span: [10, 11] },
];

const ROW_AT: Record<string, number> = { collect: 0.67, write: 0.87, cover: 0.99, test: 1.07, ok: 1.27, post: 1.42 };

const write: Variants = {
  off: { opacity: 0, x: -10, transition: { duration: 0.15, delay: 0.6 } },
  on: (at: number) => ({ opacity: 1, x: 0, transition: { duration: 0.45, ease: EASE, delay: at } }),
};
const rise: Variants = {
  off: { opacity: 0, y: 6, transition: { duration: 0.15, delay: 0.6 } },
  on: (at: number = 0) => ({ opacity: 1, y: 0, transition: { duration: 0.4, ease: EASE, delay: at } }),
};
const draw: Variants = {
  off: { scaleX: 0, transition: { duration: 0.15, delay: 0.6 } },
  on: (at: number) => ({ scaleX: 1, transition: { duration: 0.25, ease: EASE, delay: at } }),
};
const pop: Variants = {
  off: { opacity: 0, scale: 0.6, transition: { duration: 0.15, delay: 0.6 } },
  on: (at: number) => ({ opacity: 1, scale: 1, transition: { duration: 0.25, ease: EASE, delay: at + 0.1 } }),
};

export function Playbooks() {
  const active = useActiveSlide() === "playbooks";
  return (
    <Slide id="playbooks" label="Playbooks">
      <SlideHeader title="Or set the steps yourself.">
        Describe how a job should go and RushDino turns it into a Playbook: steps that always run in order, with checks
        in between. The team still plans the details inside each step.
      </SlideHeader>
      <PlaybookRun running={active} />
    </Slide>
  );
}

function PlaybookRun({ running }: { running: boolean }) {
  const reduced = useReducedMotion();
  const [phase, setPhase] = useState(0);
  const [decision, setDecision] = useState<Decision>(null);
  const view = reduced && phase < WAITING ? WAITING : phase;

  useEffect(() => {
    if (!running) {
      if (phase === 0 && decision === null) return;
      const id = window.setTimeout(() => {
        setPhase(0);
        setDecision(null);
      }, 900);
      return () => window.clearTimeout(id);
    }
    if (view === WAITING && decision === null) return;
    const wait = decision === "denied" ? 4200 : reduced && view !== DONE ? 0 : (HOLD[view] ?? 950);
    const id = window.setTimeout(() => {
      if (view === DONE || decision === "denied") {
        setPhase(0);
        setDecision(null);
      } else setPhase(reduced ? DONE : view + 1);
    }, wait);
    return () => window.clearTimeout(id);
  }, [running, reduced, phase, view, decision]);

  const decide = (d: Exclude<Decision, null>) => {
    setDecision(d);
    if (d === "approved") setPhase(WAITING + 1);
  };

  const stageStatus = (s: Stage): Status => {
    if (decision === "denied" && s.span[0] > WAITING) return "idle";
    return view >= s.span[1] ? "done" : view >= s.span[0] ? "running" : "idle";
  };
  const gateStatus = (g: Gate): Status => {
    if (g.you && decision === "denied") return "denied";
    if (view > g.at) return "done";
    if (view === g.at) return g.you ? "waiting" : "running";
    return "idle";
  };

  const stage = (id: string) => stageStatus(ROWS.find((r) => r.id === id) as Stage);
  const gate = gateStatus(ROWS.find((r) => r.id === "ok") as Gate);

  return (
    <motion.div className="mt-6 max-w-[880px] short:mt-4" initial="off" animate={running ? "on" : "off"}>
      <motion.div variants={rise} className="flex items-start gap-3">
        <span className="flex size-7 shrink-0 items-center justify-center rounded-full bg-accent-surface text-[11px] font-semibold text-accent-text">
          You
        </span>
        <p className="mt-0.5 text-[16px] leading-snug font-medium tracking-[-0.01em] text-fg sm:text-[17px]">
          <Phrase at={0.35} bar="var(--line-strong)">
            Every Friday
          </Phrase>
          ,{" "}
          <Phrase at={0.55} bar="var(--accent)" n={1} status={stage("collect")}>
            collect the week&apos;s changes
          </Phrase>
          ,{" "}
          <Phrase at={0.75} bar="var(--accent)" n={2} status={stage("write")}>
            write the release notes
          </Phrase>{" "}
          and{" "}
          <Phrase at={0.95} bar="var(--accent)" n={3} status={stage("test")}>
            run the tests
          </Phrase>
          .<br className="hidden md:block" />{" "}
          <Phrase at={1.15} bar="var(--attention-fill)" gate={gate}>
            Check with me
          </Phrase>{" "}
          before{" "}
          <Phrase at={1.3} bar="var(--accent)" n={4} status={stage("post")}>
            posting
          </Phrase>
          .
        </p>
      </motion.div>

      <div className="relative mt-2.5 overflow-hidden rounded-2xl border border-line bg-surface/80 shadow-lift">
        <div className="flex items-center justify-between gap-3 border-b border-line px-4 py-2.5 text-[13px]">
          <span className="min-w-0 truncate">
            <span className="font-semibold text-fg">Weekly release</span>{" "}
            <span className="hidden text-fg-subtle sm:inline">Sample Playbook, version 1</span>
          </span>
          <motion.span variants={rise} custom={0.35} className="flex shrink-0 items-center gap-1.5 font-medium text-fg">
            <svg
              viewBox="0 0 16 16"
              className="size-4 text-accent"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.5"
              strokeLinecap="round"
              aria-hidden
            >
              <path d="M13 8a5 5 0 1 1-1.5-3.6M13 2.5v2.5h-2.5" />
            </svg>
            Every Friday at 17:00
          </motion.span>
        </div>

        <ol className="px-3 py-2 sm:px-4">
          {ROWS.map((row, i) => (
            <motion.li
              key={row.id}
              variants={write}
              custom={ROW_AT[row.id]}
              className="relative grid grid-cols-[28px_minmax(0,1fr)] gap-x-3"
            >
              <Rail
                first={i === 0}
                last={i === ROWS.length - 1}
                lit={view > (row.kind === "stage" ? row.span[0] : row.at)}
              />
              {row.kind === "stage" ? (
                <StageRow
                  stage={row}
                  status={stageStatus(row)}
                  steps={STEPS.filter((s) => s.stage === row.id)}
                  phase={view}
                />
              ) : (
                <GateRow gate={row} status={gateStatus(row)} onDecide={decide} />
              )}
              <span className="absolute left-[14px] -translate-x-1/2 -translate-y-1/2" style={{ top: DOT_Y }}>
                {row.kind === "stage" ? (
                  <StageDot n={row.n} status={stageStatus(row)} />
                ) : (
                  <GateDot status={gateStatus(row)} />
                )}
              </span>
            </motion.li>
          ))}
        </ol>
      </div>
    </motion.div>
  );
}

function Phrase({
  at,
  bar,
  n,
  status,
  gate,
  children,
}: {
  at: number;
  bar: string;
  n?: number;
  status?: Status;
  gate?: Status;
  children: ReactNode;
}) {
  const tone =
    status === "done"
      ? "border-accent bg-accent text-on-accent"
      : status === "running"
        ? "border-accent bg-surface text-accent-text"
        : "border-line-strong bg-surface text-fg-subtle";
  return (
    <span className="whitespace-nowrap">
      <span className="relative">
        {children}
        <motion.span
          aria-hidden
          variants={draw}
          custom={at}
          className="absolute inset-x-0 -bottom-0.5 h-0.5 origin-left rounded-full"
          style={{ background: bar }}
        />
      </span>
      {n && (
        <motion.span
          aria-hidden
          variants={pop}
          custom={at}
          className={`ml-1 inline-flex size-4 -translate-y-px items-center justify-center rounded-full border align-middle text-[10px] font-bold transition-colors duration-500 ${tone}`}
        >
          {n}
        </motion.span>
      )}
      {gate && (
        <motion.span aria-hidden variants={pop} custom={at} className="ml-1.5 inline-flex -translate-y-px align-middle">
          <GateDot status={gate} small />
        </motion.span>
      )}
    </span>
  );
}

function Rail({ first, last, lit }: { first: boolean; last: boolean; lit: boolean }) {
  return (
    <span aria-hidden className="relative">
      <span
        className={`absolute left-1/2 w-0.5 -translate-x-1/2 transition-colors duration-500 ${lit ? "bg-accent" : "bg-line-strong"}`}
        style={{ top: first ? DOT_Y : 0, ...(last ? { height: DOT_Y } : { bottom: 0 }) }}
      />
    </span>
  );
}

function StageDot({ n, status }: { n: number; status: Status }) {
  const tone =
    status === "done"
      ? "border-accent bg-accent text-on-accent"
      : status === "running"
        ? "border-accent bg-surface text-accent-text shadow-[0_0_0_4px_var(--glow)]"
        : "border-line-strong bg-surface text-fg-subtle";
  return (
    <span
      className={`flex size-6 items-center justify-center rounded-full border-2 text-[11px] font-bold transition-[background-color,border-color,box-shadow,color] duration-500 ${tone}`}
    >
      {n}
    </span>
  );
}

function GateDot({ status, small }: { status: Status; small?: boolean }) {
  const tone =
    status === "done"
      ? "border-success bg-success"
      : status === "waiting"
        ? "live-dot border-attention-fill bg-attention-fill text-attention-fill"
        : status === "running"
          ? "border-accent bg-accent-surface"
          : status === "denied"
            ? "border-danger bg-danger"
            : "border-line-strong bg-surface";
  return (
    <span
      className={`block rotate-45 rounded-[3px] border-2 transition-colors duration-500 ${small ? "size-2.5" : "size-3"} ${tone}`}
    />
  );
}

function StageRow({ stage, status, steps, phase }: { stage: Stage; status: Status; steps: Step[]; phase: number }) {
  const shown = steps.filter((s) => phase >= s.span[0] && status !== "idle");
  return (
    <div className="flex min-h-10 flex-col gap-x-4 gap-y-1.5 py-1.5 sm:flex-row sm:items-center">
      <span className="flex w-52 shrink-0 items-center gap-1.5">
        <span
          className={`truncate text-[14px] font-semibold transition-colors ${status === "idle" ? "text-fg-muted" : "text-fg"}`}
        >
          {stage.name}
        </span>
        <svg
          viewBox="0 0 16 16"
          className="size-3.5 shrink-0 text-fg-subtle"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.5"
          aria-label="Required step"
          role="img"
        >
          <rect x="3.5" y="7" width="9" height="6.5" rx="1.5" />
          <path d="M5.5 7V5a2.5 2.5 0 0 1 5 0v2" />
        </svg>
      </span>
      <span
        className={`min-w-0 flex-1 flex-wrap items-center gap-1.5 sm:flex ${status === "running" ? "flex" : "hidden"}`}
      >
        <AnimatePresence initial={false} mode="popLayout">
          {shown.length === 0 ? (
            <motion.span
              key="empty"
              exit={{ opacity: 0 }}
              className="rounded-lg border border-dashed border-line-strong px-2 py-1 text-[12px] text-fg-subtle"
            >
              Planned when it starts
            </motion.span>
          ) : (
            shown.map((s) => (
              <motion.span
                key={s.label}
                layout
                initial={{ opacity: 0, scale: 0.85 }}
                animate={{ opacity: 1, scale: 1 }}
                transition={{ duration: 0.35, ease: EASE }}
              >
                <StepChip step={s} phase={phase} />
              </motion.span>
            ))
          )}
        </AnimatePresence>
      </span>
    </div>
  );
}

function StepChip({ step, phase }: { step: Step; phase: number }) {
  const status: Status = phase >= step.span[1] ? (step.fails ? "denied" : "done") : "running";
  return (
    <span
      className={`flex items-center gap-2 rounded-lg border bg-surface py-1 pr-2.5 pl-1.5 text-[12.5px] font-medium whitespace-nowrap transition-colors duration-500 ${
        status === "running"
          ? "border-accent/60 text-fg"
          : status === "denied"
            ? "border-danger/40 text-fg-muted"
            : "border-line text-fg-muted"
      }`}
    >
      {status === "running" ? (
        <AgentMark name={step.agent} size={18} status="running" />
      ) : (
        <Mark name={step.agent} size={18} />
      )}
      {step.label}
      {status === "done" && (
        <svg
          viewBox="0 0 12 12"
          className="size-3 text-success"
          fill="none"
          stroke="currentColor"
          strokeWidth="2"
          strokeLinecap="round"
          strokeLinejoin="round"
          aria-label="done"
          role="img"
        >
          <path d="M2.5 6.2 5 8.5l4.5-5" />
        </svg>
      )}
      {status === "denied" && <span className="text-danger">1 failed</span>}
    </span>
  );
}

function GateRow({
  gate,
  status,
  onDecide,
}: {
  gate: Gate;
  status: Status;
  onDecide: (d: "approved" | "denied") => void;
}) {
  const waiting = status === "waiting";
  const note = {
    idle: gate.you ? "Waits for you" : "Checked by Tri",
    running: "Checking",
    waiting: "Needs your OK",
    done: gate.you ? "You approved" : "Passed",
    denied: "You said no, so nothing was posted",
  }[status];
  return (
    <div
      className={`my-0.5 flex min-h-9 flex-wrap items-center justify-between gap-x-3 gap-y-1 rounded-lg px-2.5 py-1 text-[13px] transition-colors duration-500 ${
        waiting ? "border border-attention-fill bg-attention-surface" : "border border-transparent bg-fill/60"
      }`}
    >
      <span className="flex items-center gap-2 text-fg">
        <span className="font-medium">{gate.name}</span>
      </span>
      <span className="flex items-center gap-2">
        {status === "running" && <AgentMark name="tri" size={18} status="running" />}
        <span
          className={`font-medium ${status === "idle" ? "hidden sm:inline" : ""} ${
            waiting
              ? "text-attention"
              : status === "done"
                ? "text-success"
                : status === "denied"
                  ? "text-danger"
                  : "text-fg-subtle"
          }`}
          aria-live={gate.you ? "polite" : undefined}
        >
          {note}
        </span>
        {waiting && <Decide onDecide={onDecide} />}
      </span>
    </div>
  );
}
