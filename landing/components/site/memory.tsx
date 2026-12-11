"use client";

import { AnimatePresence, motion } from "motion/react";
import Image from "next/image";
import { forwardRef, useEffect, useState, type ReactNode } from "react";
import { EASE, Slide, SlideHeader } from "./slide";
import { useActiveSlide } from "./story-store";
import { useReducedMotion } from "./use-media";

type Row = { id: string; text: string; source: string; saved?: boolean };
type Group = { name: string; tint: string; rows: Row[] };

const START: Group[] = [
  {
    name: "Preferences",
    tint: "var(--accent)",
    rows: [
      { id: "short", text: "Short, direct replies", source: "Monday", saved: true },
      { id: "spelling", text: "British spelling in documents", source: "Aug 28" },
    ],
  },
  {
    name: "Habits",
    tint: "var(--teal)",
    rows: [
      { id: "email", text: "Checks email after lunch", source: "Sep 2" },
      { id: "drafts", text: "Writes drafts in the morning", source: "Aug 14" },
    ],
  },
  {
    name: "Rules",
    tint: "var(--rose)",
    rows: [
      { id: "weekend", text: "No client emails on weekends", source: "Monday", saved: true },
      { id: "cc", text: "Always cc Linh on invoices", source: "Aug 9" },
    ],
  },
];

const THINKING = 1;
const GOT = 2;
const STORED = 3;
const ASKED = 4;
const RECALL = 5;
const REPLY = 6;
const USED = 7;
const HOLD: Record<number, number> = { 0: 800, 1: 1000, 2: 300, 3: 1500, 4: 700, 5: 1100, 6: 300 };
const ENTER: Record<string, number> = { short: 0.35, weekend: 0.47 };

export function Memory() {
  const active = useActiveSlide() === "memory";
  return (
    <Slide id="memory" label="Memory">
      <SlideHeader title="It remembers, so you don't have to repeat yourself.">
        Your preferences, habits and rules for how work gets done. You can read, edit or forget any of it.
      </SlideHeader>
      <MemoryScene running={active} />
    </Slide>
  );
}

function MemoryScene({ running }: { running: boolean }) {
  const reduced = useReducedMotion();
  const [phase, setPhase] = useState(0);
  const [groups, setGroups] = useState(START);
  const [editing, setEditing] = useState<string | null>(null);
  const [tab, setTab] = useState(0);
  const view = reduced ? USED : phase;
  const changed = JSON.stringify(groups) !== JSON.stringify(START);
  const count = groups.reduce((n, g) => n + g.rows.filter((r) => !r.saved || view >= STORED).length, 0);

  useEffect(() => {
    if (reduced || (running && phase >= USED) || (!running && phase === 0)) return;
    const id = window.setTimeout(() => setPhase(running ? phase + 1 : 0), running ? HOLD[phase] : 900);
    return () => window.clearTimeout(id);
  }, [running, reduced, phase]);

  const edit = (id: string, text: string) =>
    setGroups((all) => all.map((g) => ({ ...g, rows: g.rows.map((r) => (r.id === id ? { ...r, text } : r)) })));
  const forget = (id: string) =>
    setGroups((all) => all.map((g) => ({ ...g, rows: g.rows.filter((r) => r.id !== id) })));

  return (
    <div className="mt-7 grid max-w-[880px] gap-4 sm:grid-cols-[minmax(0,5fr)_minmax(0,6fr)] sm:gap-5 short:mt-5">
      <Chat phase={view} />
      <p className="flex flex-wrap items-baseline gap-x-2 text-[15px] text-fg sm:hidden">
        <span className="font-semibold text-accent-text">RushDino</span>
        <span>“Saturday&apos;s a weekend, and you don&apos;t email clients then. Want a short draft for Monday?”</span>
        <span className="text-[13px] text-fg-subtle">used 2 memories</span>
      </p>

      <div className="relative overflow-hidden rounded-2xl border border-line bg-surface shadow-lift">
        <div className="flex items-center justify-between gap-3 border-b border-line px-4 py-2.5 text-[13px]">
          <span className="font-semibold text-fg">Memory</span>
          <span className="flex items-center gap-3 text-fg-subtle">
            {changed && (
              <button
                type="button"
                onClick={() => setGroups(START)}
                className="font-medium text-accent-text hover:underline"
              >
                Reset sample
              </button>
            )}
            <span>{count} memories</span>
          </span>
        </div>

        <div className="flex gap-1 px-3 pt-3 sm:hidden" role="tablist" aria-label="Memory groups">
          {groups.map((g, i) => (
            <button
              key={g.name}
              type="button"
              role="tab"
              aria-selected={tab === i}
              onClick={() => setTab(i)}
              className={`h-8 rounded-lg px-3 text-sm font-medium ${tab === i ? "bg-fill-strong text-fg" : "bg-fill text-fg-muted"}`}
            >
              {g.name}
            </button>
          ))}
        </div>

        <div className="flex flex-col gap-1 p-2 sm:gap-0.5">
          {groups.map((g, i) => (
            <section key={g.name} className={tab === i ? "" : "hidden sm:block"}>
              <h3 className="hidden items-center gap-2 px-2.5 pt-1.5 pb-0.5 text-[12.5px] font-semibold text-fg-muted sm:flex">
                <span className="size-2 rounded-full" style={{ background: g.tint }} />
                {g.name}
              </h3>
              <ul>
                <AnimatePresence initial={false}>
                  {g.rows
                    .filter((r) => !r.saved || view >= STORED)
                    .map((r) => (
                      <motion.li
                        key={r.id}
                        initial={{ opacity: 0, height: 0 }}
                        animate={{
                          opacity: 1,
                          height: "auto",
                          transition: { duration: 0.4, ease: EASE, delay: ENTER[r.id] ?? 0 },
                        }}
                        exit={{ opacity: 0, height: 0, transition: { duration: 0.25, ease: EASE } }}
                        className="overflow-hidden"
                      >
                        <MemoryRow
                          row={r}
                          tint={g.tint}
                          status={
                            !r.saved
                              ? null
                              : view >= USED
                                ? "used"
                                : view >= RECALL
                                  ? "recall"
                                  : view === STORED
                                    ? "saved"
                                    : null
                          }
                          delay={r.id === "weekend" ? 370 : 250}
                          editing={editing === r.id}
                          onEdit={() => setEditing(r.id)}
                          onChange={(text) => edit(r.id, text)}
                          onDone={() => setEditing(null)}
                          onForget={() => forget(r.id)}
                        />
                      </motion.li>
                    ))}
                </AnimatePresence>
              </ul>
            </section>
          ))}
        </div>
      </div>
    </div>
  );
}

const IN = {
  layout: "position" as const,
  initial: { opacity: 0, y: 8 },
  animate: { opacity: 1, y: 0 },
  exit: { opacity: 0, transition: { duration: 0.18 } },
};
const step = (delay = 0) => ({ duration: 0.35, ease: EASE, delay });
const enter = (delay = 0) => ({ layout: step(), opacity: step(delay), y: step(delay) });

function Chat({ phase }: { phase: number }) {
  return (
    <div className="relative hidden h-[344px] flex-col justify-end gap-2.5 overflow-hidden rounded-2xl border border-line bg-surface-sunken/70 p-3 text-[14px] leading-snug [mask-image:linear-gradient(transparent,black_10%)] sm:flex">
      <AnimatePresence initial={false} mode="popLayout">
        <Day key="mon">Monday</Day>
        <Bubble key="mon-you" you>
          Keep replies short. And never email clients on weekends.
        </Bubble>
        {phase === THINKING && <Typing key="think-1" />}
        {phase >= GOT && (
          <Bubble key="got" delay={0.08}>
            Got it.
          </Bubble>
        )}
        {phase >= STORED && (
          <Receipt key="saved">
            <Saved text="Short, direct replies" tint="var(--accent)" delay={0} />
            <Saved text="No client emails on weekends" tint="var(--rose)" delay={0.1} />
          </Receipt>
        )}
        {phase >= ASKED && <Day key="thu">Thursday</Day>}
        {phase >= ASKED && (
          <Bubble key="thu-you" you delay={0.12}>
            Send Acme a follow-up on Saturday.
          </Bubble>
        )}
        {phase === RECALL && <Typing key="think-2" />}
        {phase >= REPLY && (
          <Bubble key="reply" delay={0.08}>
            Saturday&apos;s a weekend, and you don&apos;t email clients then. Want a short draft for Monday?
          </Bubble>
        )}
        {phase >= USED && (
          <Receipt key="used">
            <span className="text-[12px] font-medium text-accent-text">Used 2 memories</span>
          </Receipt>
        )}
      </AnimatePresence>
    </div>
  );
}

const Typing = forwardRef<HTMLDivElement>(function Typing(_, ref) {
  return (
    <Bubble ref={ref}>
      <span aria-hidden className="flex h-5 w-8 items-center gap-1">
        {[0, 1, 2].map((i) => (
          <motion.span
            key={i}
            className="size-1.5 rounded-full bg-fg-subtle"
            animate={{ y: [0, -3, 0], opacity: [0.4, 1, 0.4] }}
            transition={{ duration: 0.9, repeat: Infinity, delay: i * 0.15 }}
          />
        ))}
      </span>
    </Bubble>
  );
});

const Day = forwardRef<HTMLParagraphElement, { children: ReactNode }>(function Day({ children }, ref) {
  return (
    <motion.p ref={ref} {...IN} transition={enter()} className="pt-1 text-center text-[11px] text-fg-subtle">
      {children}
    </motion.p>
  );
});

const Bubble = forwardRef<HTMLDivElement, { you?: boolean; delay?: number; children: ReactNode }>(function Bubble(
  { you, delay, children },
  ref,
) {
  return (
    <motion.div
      ref={ref}
      {...IN}
      transition={enter(delay)}
      className={`flex max-w-[84%] items-end gap-1.5 ${you ? "self-end" : "self-start"}`}
    >
      {!you && <Image src="/app-icon.png" alt="" width={20} height={20} className="size-5 shrink-0 rounded-md" />}
      <span
        className={`rounded-2xl px-3 py-2 ${
          you ? "rounded-br-md bg-accent-surface text-fg" : "rounded-bl-md border border-line bg-surface text-fg"
        }`}
      >
        {children}
      </span>
    </motion.div>
  );
});

const Receipt = forwardRef<HTMLDivElement, { delay?: number; children: ReactNode }>(function Receipt(
  { delay, children },
  ref,
) {
  return (
    <motion.div ref={ref} {...IN} transition={enter(delay)} className="-mt-1 flex flex-wrap gap-1 pl-[26px]">
      {children}
    </motion.div>
  );
});

function Saved({ text, tint, delay }: { text: string; tint: string; delay: number }) {
  return (
    <motion.span
      initial={{ opacity: 0, y: 8 }}
      animate={{ opacity: 1, y: 0 }}
      transition={step(delay)}
      className="flex items-center gap-1.5 rounded-md border border-line bg-surface px-1.5 py-0.5 text-[12px] text-fg-muted"
    >
      <span className="size-1.5 rounded-full" style={{ background: tint }} />
      Saved: {text}
    </motion.span>
  );
}

function MemoryRow({
  row,
  tint,
  status,
  delay,
  editing,
  onEdit,
  onChange,
  onDone,
  onForget,
}: {
  row: Row;
  tint: string;
  status: "saved" | "recall" | "used" | null;
  delay: number;
  editing: boolean;
  onEdit: () => void;
  onChange: (text: string) => void;
  onDone: () => void;
  onForget: () => void;
}) {
  const lit = status === "used";
  return (
    <div
      className={`group flex min-h-8 items-center gap-2.5 rounded-lg border px-2.5 py-1 transition-colors duration-500 ${
        lit
          ? "border-accent/50 bg-accent-surface/60"
          : status === "recall"
            ? "border-accent/40"
            : "border-transparent hover:bg-fill/60"
      }`}
      style={{ transitionDelay: lit ? `${delay}ms` : "0ms" }}
    >
      <span aria-hidden className="h-4 w-[3px] shrink-0 rounded-full" style={{ background: tint }} />
      <span className="min-w-0 flex-1">
        {editing ? (
          <input
            autoFocus
            aria-label="Edit memory"
            value={row.text}
            onChange={(e) => onChange(e.target.value)}
            onBlur={onDone}
            onKeyDown={(e) => e.key === "Enter" && onDone()}
            className="w-full rounded-md border border-accent bg-surface px-1.5 py-0.5 text-[14px] text-fg outline-none"
          />
        ) : (
          <span className="block truncate text-[14px] text-fg">{row.text}</span>
        )}
      </span>
      <span className="relative flex shrink-0 items-center justify-end">
        <span
          className={`text-[12px] whitespace-nowrap transition-opacity sm:group-focus-within:opacity-0 sm:group-hover:opacity-0 ${
            lit ? "font-medium text-accent-text" : status === "saved" ? "text-fg-muted" : "text-fg-subtle"
          } ${editing ? "hidden" : "hidden sm:inline"}`}
        >
          {lit ? "Used just now" : status === "saved" ? "Saved just now" : row.source}
        </span>
        <span className="flex gap-0.5 transition-opacity sm:absolute sm:right-0 sm:opacity-0 sm:group-focus-within:opacity-100 sm:group-hover:opacity-100">
          <button
            type="button"
            onClick={onEdit}
            className="rounded-md px-1.5 py-0.5 text-[12px] text-fg-muted hover:bg-fill hover:text-fg"
          >
            Edit
          </button>
          <button
            type="button"
            onClick={onForget}
            className="rounded-md px-1.5 py-0.5 text-[12px] text-danger hover:bg-danger-surface"
          >
            Forget
          </button>
        </span>
      </span>
    </div>
  );
}
