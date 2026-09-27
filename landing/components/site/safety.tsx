"use client";

import { AnimatePresence, motion } from "motion/react";
import { useEffect, useState } from "react";
import { crewLabel, Mark, type CrewName } from "./crew";
import { EASE, Slide, SlideHeader } from "./slide";

const REQUESTS: { agent: CrewName; action: string; detail: string; project: string }[] = [
  { agent: "anky", action: "Run Claude Code", detail: "Fix the failing parser test", project: "launch-site" },
  { agent: "bronto", action: "Delete 12 files", detail: "Old build output in old-builds/", project: "launch-site" },
  { agent: "ptera", action: "Run a script from the internet", detail: "install.sh from example.com", project: "research" },
];

type Outcome = "approved" | "denied" | null;

export function Safety() {
  const [on, setOn] = useState(true);
  const [index, setIndex] = useState(0);
  const [outcome, setOutcome] = useState<Outcome>(null);
  const request = REQUESTS[index];

  useEffect(() => {
    if (!outcome) return;
    const id = window.setTimeout(() => {
      setOutcome(null);
      setIndex((i) => (i + 1) % REQUESTS.length);
    }, 1800);
    return () => window.clearTimeout(id);
  }, [outcome]);

  return (
    <Slide id="safety" label="Safety">
      <SlideHeader title="Nothing risky without your OK.">
        Risky actions wait for your approval, experiments run in a sandbox, and one switch pauses every plan and
        automation.
      </SlideHeader>

      <div className="mt-7 max-w-[720px] short:mt-5">
        <div className="relative min-h-[164px]">
          <AnimatePresence mode="wait" initial={false}>
            {on ? (
              <motion.div
                key={index}
                initial={{ opacity: 0, x: 40, rotate: 1.5 }}
                animate={{ opacity: 1, x: 0, rotate: 0 }}
                exit={{ opacity: 0, x: -40, rotate: -1.5 }}
                transition={{ duration: 0.4, ease: EASE }}
              >
                <Ticket request={request} outcome={outcome} onDecide={setOutcome} />
              </motion.div>
            ) : (
              <motion.div
                key="paused"
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                className="flex h-[164px] flex-col items-start justify-center rounded-2xl border border-dashed border-line-strong px-6"
              >
                <p className="text-[17px] font-semibold text-fg">Plans and automations are on hold.</p>
                <p className="mt-1 text-[14px] text-fg-muted">Plans and automations wait until you switch back on. You can still chat.</p>
              </motion.div>
            )}
          </AnimatePresence>
        </div>

        <div className="mt-4 grid gap-4 sm:grid-cols-2">
          <div className="flex items-center justify-between gap-4 rounded-2xl border border-line bg-surface px-5 py-4 shadow-lift">
            <div>
              <p className="text-[15px] font-semibold text-fg">Master Switch</p>
              <p className="mt-0.5 text-[13px] text-fg-muted">{on ? "On. Agents can work." : "Off. Plans and automations paused."}</p>
            </div>
            <button
              type="button"
              role="switch"
              aria-checked={on}
              aria-label="Master Switch"
              onClick={() => setOn((v) => !v)}
              className={`relative h-10 w-[76px] shrink-0 rounded-full border transition-colors duration-300 ${
                on ? "border-accent bg-accent" : "border-line-strong bg-fill-strong"
              } shadow-[inset_0_2px_5px_rgb(0_0_0/0.25)]`}
            >
              <motion.span
                className="absolute top-[3px] left-[3px] flex size-8 items-center justify-center rounded-full bg-[linear-gradient(180deg,#fff,#dcdde6)] shadow-[0_2px_6px_rgb(0_0_0/0.35)]"
                animate={{ x: on ? 36 : 0 }}
                transition={{ type: "spring", stiffness: 500, damping: 30 }}
              >
                <span className="flex gap-[3px]">
                  <span className="h-3 w-px bg-black/20" />
                  <span className="h-3 w-px bg-black/20" />
                  <span className="h-3 w-px bg-black/20" />
                </span>
              </motion.span>
            </button>
          </div>

          <div className="relative overflow-hidden rounded-2xl border border-accent/40 bg-accent-surface/40 px-5 py-4 backdrop-blur-md">
            <span
              aria-hidden
              className="absolute -top-10 -right-10 size-32 rounded-full"
              style={{ background: "radial-gradient(closest-side, var(--glow), transparent)" }}
            />
            <p className="relative flex items-center justify-between text-[15px] font-semibold text-fg">
              Sandbox
              <span className="flex items-center gap-1.5 text-[12px] font-medium text-accent-text">
                <span className="size-3 animate-spin rounded-full border-2 border-accent/25 border-t-accent motion-reduce:animate-none" />
                experiment running
              </span>
            </p>
            <ul className="relative mt-2 flex flex-col gap-1 text-[13px] text-fg-muted">
              <li className="flex items-center gap-2">
                <Icon d="M2 6.5a9 9 0 0 1 12 0M4.5 9a5.5 5.5 0 0 1 7 0M7 11.5a2 2 0 0 1 2 0M2.5 2.5l11 11" /> No network access
              </li>
              <li className="flex items-center gap-2">
                <Icon d="M5 2.5h6.5v9H5zM3 5v8.5h6.5" /> Writes only to its own copy
              </li>
            </ul>
          </div>
        </div>
      </div>
    </Slide>
  );
}

function Ticket({
  request,
  outcome,
  onDecide,
}: {
  request: (typeof REQUESTS)[number];
  outcome: Outcome;
  onDecide: (o: Exclude<Outcome, null>) => void;
}) {
  return (
    <div className="relative grid overflow-hidden rounded-2xl border sm:grid-cols-[1fr_auto] border-attention-fill/60 bg-attention-surface shadow-[0_28px_60px_-30px_color-mix(in_srgb,var(--attention-fill)_70%,transparent)]">
      <div className="min-w-0 px-5 py-4">
        <div className="flex items-center justify-between gap-3">
          <span className="flex items-center gap-2 text-[13px] font-semibold whitespace-nowrap text-attention">
            <span className="live-dot size-2 rounded-full bg-attention-fill text-attention-fill" />
            Needs your OK
          </span>
          <span className="text-[12px] text-fg-subtle">Sample request</span>
        </div>
        <p className="mt-2 font-display text-[22px] leading-tight font-bold tracking-[-0.02em] text-fg sm:truncate sm:text-[26px]">{request.action}</p>
        <p className="truncate text-[14px] text-fg-muted">{request.detail}</p>
        <div className="mt-3 flex items-center gap-4 border-t border-dashed border-attention-fill/40 pt-2.5 text-[12.5px] text-fg-muted">
          <span className="flex items-center gap-1.5">
            <Mark name={request.agent} size={18} />
            {crewLabel(request.agent)}
          </span>
          <span>
            Project <span className="font-medium text-fg">{request.project}</span>
          </span>
        </div>
      </div>

      <div className="relative grid grid-cols-2 gap-2 border-t border-dashed border-attention-fill/40 px-4 py-3 sm:flex sm:w-[156px] sm:flex-col sm:items-stretch sm:justify-center sm:border-t-0 sm:py-0">
        <span aria-hidden className="absolute inset-y-4 left-0 hidden border-l border-dashed border-attention-fill/50 sm:block" />
        <button
          type="button"
          disabled={outcome !== null}
          onClick={() => onDecide("approved")}
          className="h-10 rounded-xl bg-accent text-sm font-semibold text-on-accent transition-colors hover:bg-accent-hover disabled:opacity-40"
        >
          Approve
        </button>
        <button
          type="button"
          disabled={outcome !== null}
          onClick={() => onDecide("denied")}
          className="h-10 rounded-xl border border-line-strong bg-surface text-sm font-semibold text-fg transition-colors hover:bg-fill disabled:opacity-40"
        >
          Deny
        </button>
      </div>

      <AnimatePresence>
        {outcome && (
          <motion.span
            key={outcome}
            initial={{ opacity: 0, scale: 1.8, rotate: -18 }}
            animate={{ opacity: 1, scale: 1, rotate: -12 }}
            transition={{ type: "spring", stiffness: 380, damping: 18 }}
            aria-live="polite"
            className={`pointer-events-none absolute top-1/2 left-[38%] -translate-x-1/2 -translate-y-1/2 rounded-xl border-[3px] px-4 py-1 font-display text-[30px] font-bold tracking-[-0.01em] ${
              outcome === "approved" ? "border-success text-success" : "border-danger text-danger"
            }`}
          >
            {outcome === "approved" ? "Approved" : "Denied, nothing ran"}
          </motion.span>
        )}
      </AnimatePresence>
    </div>
  );
}

function Icon({ d }: { d: string }) {
  return (
    <svg viewBox="0 0 16 16" className="size-4 shrink-0 text-accent-text" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
      <path d={d} />
    </svg>
  );
}
