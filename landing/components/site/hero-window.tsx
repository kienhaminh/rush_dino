"use client";

import { AnimatePresence, motion } from "motion/react";
import Image from "next/image";
import { useEffect, useState, type ReactNode } from "react";
import { AgentMark, type CrewName, type Status } from "./crew";
import { EASE } from "./slide";
import { useReducedMotion } from "./use-media";

const REQUEST = "Get the launch page ready for Friday.";
const THINKING = 1;
const REPLY = 2;
const CARDS = 3;
const ASK = 5;
const HOLD: Record<number, number> = { 0: 300, 1: 800, 2: 500, 3: 1400, 4: 1400 };

const STEPS: { label: string; agent: CrewName; at: [number, number] }[] = [
  { label: "Gather facts", agent: "ptera", at: [3, 4] },
  { label: "Write copy", agent: "para", at: [4, 5] },
  { label: "Checklist", agent: "bronto", at: [4, 5] },
  { label: "Update the site", agent: "anky", at: [ASK, 99] },
];

const ICON = {
  chat: "M2.5 4.5a2 2 0 0 1 2-2h7a2 2 0 0 1 2 2v4.5a2 2 0 0 1-2 2H7l-3 2.5v-2.5h0a2 2 0 0 1-1.5-2z",
  herd: "M6 7a2.2 2.2 0 1 0 0-4.4A2.2 2.2 0 0 0 6 7zM2 13a4 4 0 0 1 8 0M11 7.2a1.9 1.9 0 1 0 0-3.8M11.5 9.3A3.4 3.4 0 0 1 14 13",
  plans: "M4 3v10M4 8h4.5a3 3 0 0 0 3-3V3M11.5 13v-2.5",
  brain:
    "M8 3.5a2.5 2.5 0 0 0-4.6 1.4A2.6 2.6 0 0 0 4 10a2.3 2.3 0 0 0 4 1.7zm0 0a2.5 2.5 0 0 1 4.6 1.4A2.6 2.6 0 0 1 12 10a2.3 2.3 0 0 1-4 1.7",
  approvals: "M8 2.2 3 4v4c0 3 2.2 5 5 5.8 2.8-.8 5-2.8 5-5.8V4zM5.8 8l1.6 1.6L10.4 6.5",
};

const SIDEBAR = [
  { name: "Chat", icon: ICON.chat },
  { name: "The Herd", icon: ICON.herd },
  { name: "Plans", icon: ICON.plans },
  { name: "Brain", icon: ICON.brain },
  { name: "Approvals", icon: ICON.approvals },
];

export function HeroWindow({ running }: { running: boolean }) {
  const reduced = useReducedMotion();
  const [phase, setPhase] = useState(0);
  const [typed, setTyped] = useState(0);
  const view = reduced ? ASK : phase;
  const text = reduced ? REQUEST : REQUEST.slice(0, typed);

  useEffect(() => {
    if (!running) {
      if (phase === 0 && typed === 0) return;
      const id = window.setTimeout(() => {
        setPhase(0);
        setTyped(0);
      }, 900);
      return () => window.clearTimeout(id);
    }
    if (reduced || phase >= ASK) return;
    if (phase === 0 && typed < REQUEST.length) {
      const id = window.setTimeout(() => setTyped((n) => n + 1), typed === 0 ? 600 : 42);
      return () => window.clearTimeout(id);
    }
    const id = window.setTimeout(() => setPhase(phase + 1), HOLD[phase]);
    return () => window.clearTimeout(id);
  }, [running, reduced, phase, typed]);

  const step = (s: (typeof STEPS)[number]): Status => {
    if (s.agent === "anky" && view >= ASK) return "waiting";
    return view >= s.at[1] ? "done" : view >= s.at[0] ? "running" : "idle";
  };
  const done = STEPS.filter((s) => step(s) === "done").length;
  const asking = view >= ASK;

  return (
    <div className="overflow-hidden rounded-[14px] border border-line-strong bg-surface shadow-[0_40px_80px_-40px_rgb(15_16_40/0.5),0_12px_28px_-18px_rgb(0_0_0/0.35)]">
      <div className="relative flex h-[34px] items-center border-b border-line bg-surface-sunken/60 px-3.5">
        <span className="flex gap-2" aria-hidden>
          <span className="size-3 rounded-full bg-[#ff5f57]" />
          <span className="size-3 rounded-full bg-[#febc2e]" />
          <span className="size-3 rounded-full bg-[#28c840]" />
        </span>
        <span className="absolute inset-x-0 text-center text-[12.5px] font-semibold text-fg-muted">RushDino</span>
      </div>

      <div className="grid sm:grid-cols-[148px_minmax(0,1fr)]">
        <nav aria-hidden className="hidden flex-col gap-0.5 border-r border-line bg-surface-sunken/40 p-2 sm:flex">
          {SIDEBAR.map((item) => (
            <span
              key={item.name}
              className={`flex h-7 items-center gap-2 rounded-md px-2 text-[12.5px] ${
                item.name === "Chat" ? "bg-accent-surface font-medium text-accent-text" : "text-fg-muted"
              }`}
            >
              <svg
                viewBox="0 0 16 16"
                className="size-3.5 shrink-0"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.4"
                strokeLinecap="round"
                strokeLinejoin="round"
              >
                <path d={item.icon} />
              </svg>
              <span className="flex-1">{item.name}</span>
              <AnimatePresence>
                {item.name === "Plans" && view >= CARDS && <Badge key="p">1</Badge>}
                {item.name === "Approvals" && asking && (
                  <Badge key="a" amber>
                    1
                  </Badge>
                )}
              </AnimatePresence>
            </span>
          ))}
        </nav>

        <div className="flex min-w-0 flex-col gap-3 p-3">
          <div className="flex flex-col justify-end gap-2 sm:h-[72px]">
            <p className="ml-auto max-w-[85%] rounded-2xl rounded-br-md bg-accent-surface px-3 py-1.5 text-[13.5px] leading-snug text-fg">
              {text || <span className="opacity-50">Message RushDino</span>}
              {!reduced && phase === 0 && (
                <span className="caret ml-0.5 inline-block h-[0.95em] w-[2px] translate-y-[0.12em] rounded-full bg-fg" />
              )}
            </p>
            <div className="hidden min-h-[30px] items-end gap-2 sm:flex">
              <AnimatePresence mode="popLayout" initial={false}>
                {view >= THINKING && (
                  <motion.span key="avatar" initial={{ opacity: 0 }} animate={{ opacity: 1 }} className="shrink-0">
                    <Image src="/mascot.png" alt="" width={22} height={22} className="size-[22px]" />
                  </motion.span>
                )}
                {view === THINKING && (
                  <motion.span
                    key="dots"
                    initial={{ opacity: 0, y: 6 }}
                    animate={{ opacity: 1, y: 0 }}
                    exit={{ opacity: 0, transition: { duration: 0.15 } }}
                    transition={{ duration: 0.3, ease: EASE }}
                    className="flex h-[30px] items-center gap-1 rounded-2xl rounded-bl-md border border-line bg-surface-sunken px-3"
                  >
                    {[0, 1, 2].map((i) => (
                      <motion.span
                        key={i}
                        className="size-1.5 rounded-full bg-fg-subtle"
                        animate={{ y: [0, -2.5, 0], opacity: [0.4, 1, 0.4] }}
                        transition={{ duration: 0.9, repeat: Infinity, delay: i * 0.15 }}
                      />
                    ))}
                  </motion.span>
                )}
                {view >= REPLY && (
                  <motion.p
                    key="reply"
                    initial={{ opacity: 0, y: 6 }}
                    animate={{ opacity: 1, y: 0 }}
                    transition={{ duration: 0.35, ease: EASE, delay: 0.08 }}
                    className="rounded-2xl rounded-bl-md border border-line bg-surface-sunken px-3 py-1.5 text-[13.5px] leading-snug text-fg"
                  >
                    On it. Four steps, and I&apos;ll check with you before the site changes.
                  </motion.p>
                )}
              </AnimatePresence>
            </div>
          </div>

          <div className="grid h-[140px] gap-3 sm:grid-cols-[minmax(0,1.75fr)_minmax(0,1fr)_minmax(0,1fr)]">
            <Card show={view >= CARDS} delay={0}>
              <p className="flex items-center justify-between gap-2 text-[11px] font-medium">
                <Label icon={ICON.plans}>Plan</Label>
                <span className={asking ? "text-attention" : "text-fg-subtle"}>
                  {asking ? "Waiting for your OK" : `${done} of ${STEPS.length} done`}
                </span>
              </p>
              <p className="mt-1 text-[13.5px] font-semibold text-fg">Launch page</p>
              <ul className="mt-2.5 grid grid-cols-2 gap-x-3 gap-y-1.5">
                {STEPS.map((s) => {
                  const st = step(s);
                  return (
                    <li key={s.label} className="flex h-[22px] min-w-0 items-center gap-2">
                      <AgentMark name={s.agent} size={20} status={st === "done" ? "idle" : st} />
                      <span
                        className={`truncate text-[12.5px] transition-colors ${
                          st === "done" ? "text-fg-muted" : st === "waiting" ? "font-medium text-attention" : "text-fg"
                        }`}
                      >
                        {s.label}
                      </span>
                      {st === "done" && (
                        <svg
                          viewBox="0 0 12 12"
                          className="size-3 shrink-0 text-success"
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
                    </li>
                  );
                })}
              </ul>
            </Card>
            <Card show={view >= CARDS} delay={0.12} wide>
              <p className="text-[11px] font-medium text-fg-subtle">
                <Label icon={ICON.brain}>Brain</Label>
              </p>
              <p className="mt-1 text-[13.5px] font-semibold text-fg">Used 2 memories</p>
              <p className="mt-1 text-[12.5px] leading-snug text-fg-muted">Short copy, British spelling</p>
            </Card>
            <Card show={asking} delay={0} amber wide>
              <p className="text-[11px] font-medium text-attention">
                <Label icon={ICON.approvals}>Approvals</Label>
              </p>
              <p className="mt-2 flex items-center gap-2">
                <AgentMark name="anky" size={20} status="idle" />
                <span className="truncate text-[13.5px] font-semibold text-fg">Update the site</span>
              </p>
              <p className="mt-2.5 flex items-center gap-1.5 text-[12.5px] font-semibold text-attention">
                <span className="live-dot size-1.5 rounded-full bg-attention-fill text-attention-fill" />
                Needs your OK
              </p>
            </Card>
          </div>
        </div>
      </div>
    </div>
  );
}

function Label({ icon, children }: { icon: string; children: ReactNode }) {
  return (
    <span className="flex items-center gap-1.5">
      <svg
        viewBox="0 0 16 16"
        className="size-3"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
        strokeLinejoin="round"
        aria-hidden
      >
        <path d={icon} />
      </svg>
      {children}
    </span>
  );
}

function Badge({ amber, children }: { amber?: boolean; children: ReactNode }) {
  return (
    <motion.span
      initial={{ scale: 0 }}
      animate={{ scale: 1 }}
      exit={{ scale: 0 }}
      transition={{ type: "spring", stiffness: 500, damping: 20 }}
      className={`flex h-4 min-w-4 items-center justify-center rounded-full px-1 text-[10px] font-semibold ${
        amber ? "bg-attention-fill text-canvas" : "bg-accent text-on-accent"
      }`}
    >
      {children}
    </motion.span>
  );
}

function Card({
  show,
  delay,
  amber,
  wide,
  children,
}: {
  show: boolean;
  delay: number;
  amber?: boolean;
  wide?: boolean;
  children: ReactNode;
}) {
  return (
    <div className={wide ? "hidden sm:block" : ""}>
      <AnimatePresence>
        {show && (
          <motion.div
            initial={{ opacity: 0, y: 10 }}
            animate={{ opacity: 1, y: 0 }}
            exit={{ opacity: 0, transition: { duration: 0.2 } }}
            transition={{ duration: 0.4, ease: EASE, delay }}
            className={`h-full rounded-xl border p-3 ${
              amber
                ? "border-attention-fill bg-attention-surface shadow-[0_0_0_4px_color-mix(in_srgb,var(--attention-fill)_18%,transparent)]"
                : "border-line bg-surface shadow-lift"
            }`}
          >
            {children}
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}
