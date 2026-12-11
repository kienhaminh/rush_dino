"use client";

import { AnimatePresence, motion } from "motion/react";
import { useState, type ReactNode } from "react";
import { EASE, Slide, SlideHeader } from "./slide";

type Status = "proposed" | "applied" | "approved" | "rejected" | "undone";
type Change = { id: string; kind: string; text: string; note?: string; applies?: string; notFor?: string };

const CHANGES: Change[] = [
  { id: "memory", kind: "New memory", text: "Prefers bullet summaries", note: "From your correction on Tuesday" },
  {
    id: "guidance",
    kind: "New guidance",
    text: "When summarizing research, lead with a bullet list.",
    applies: "Summarize three competitors",
    notFor: "Draft a reply to Acme",
  },
];

const START: Record<string, Status> = { memory: "applied", guidance: "proposed" };

const OUTCOME: Record<Exclude<Status, "proposed">, string> = {
  applied: "Applied",
  approved: "Approved",
  rejected: "Rejected",
  undone: "Undone",
};

export function Learning() {
  const [status, setStatus] = useState(START);
  const set = (id: string, next: Status) => setStatus((all) => ({ ...all, [id]: next }));
  const changed = CHANGES.some((c) => status[c.id] !== START[c.id]);
  const proposed = CHANGES.filter((c) => status[c.id] === "proposed");
  const decided = CHANGES.filter((c) => status[c.id] !== "proposed");

  return (
    <Slide id="learning" label="Learning">
      <SlideHeader title="Gets better as you use it.">
        When things are quiet, RushDino dreams: it looks back over your chats and proposes what to remember or do
        differently. Routine memory changes it applies itself. Changes that reach Main or the team wait for your OK.
      </SlideHeader>

      <div className="mt-7 max-w-[880px] short:mt-5">
        <div className="overflow-hidden rounded-2xl border border-line bg-surface shadow-lift">
          <div className="flex items-center gap-2 border-b border-line bg-surface-sunken px-4 py-2.5 text-[13px]">
            <span className="font-medium text-fg">Learning</span>
            <span className="ml-auto flex items-center gap-3 text-fg-subtle">
              {changed && (
                <button
                  type="button"
                  onClick={() => setStatus(START)}
                  className="font-medium text-accent-text hover:underline"
                >
                  Reset sample
                </button>
              )}
              <span>Sample dream</span>
            </span>
          </div>

          <div className="min-h-[300px] px-2 py-2 sm:min-h-[272px]">
            <Section title="Proposed changes" count={proposed.length}>
              {proposed.length === 0 && <li className="px-2.5 py-2 text-[13px] text-fg-subtle">Nothing waits for you.</li>}
              {proposed.map((c) => (
                <Row
                  key={c.id}
                  change={c}
                  actions={
                    <>
                      <button
                        type="button"
                        onClick={() => set(c.id, "rejected")}
                        className="h-8 rounded-lg px-3 text-[13px] font-medium text-fg transition-colors hover:bg-fill"
                      >
                        Reject
                      </button>
                      <button
                        type="button"
                        onClick={() => set(c.id, "approved")}
                        className="h-8 rounded-lg bg-primary px-3.5 text-[13px] font-semibold text-on-primary transition-colors hover:bg-primary-hover"
                      >
                        Approve
                      </button>
                    </>
                  }
                />
              ))}
            </Section>
            <Section title="Changes" count={decided.length}>
              {decided.map((c) => {
                const outcome = status[c.id] as Exclude<Status, "proposed">;
                const kept = outcome === "applied" || outcome === "approved";
                return (
                  <Row
                    key={c.id}
                    change={c}
                    actions={
                      <>
                        <span
                          className={`rounded-md px-2 py-0.5 text-[12px] font-semibold ${
                            kept ? "bg-success/15 text-success" : "bg-fill text-fg-muted"
                          }`}
                          aria-live="polite"
                        >
                          {OUTCOME[outcome]}
                        </span>
                        {kept && (
                          <button
                            type="button"
                            onClick={() => set(c.id, "undone")}
                            className="h-8 rounded-lg px-2.5 text-[13px] font-medium text-accent-text transition-colors hover:bg-fill"
                          >
                            Undo
                          </button>
                        )}
                      </>
                    }
                  />
                );
              })}
            </Section>
          </div>
        </div>
      </div>
    </Slide>
  );
}

function Section({ title, count, children }: { title: string; count: number; children: ReactNode }) {
  return (
    <section>
      <h3 className="flex items-center gap-2 px-2.5 pt-2 pb-1 text-[12.5px] font-semibold text-fg-muted">
        {title}
        <span className="rounded-full bg-fill px-1.5 text-[11px] font-medium text-fg-subtle tabular-nums">{count}</span>
      </h3>
      <ul>
        <AnimatePresence initial={false}>{children}</AnimatePresence>
      </ul>
    </section>
  );
}

function Row({ change, actions }: { change: Change; actions: ReactNode }) {
  return (
    <motion.li
      initial={{ opacity: 0, y: 6 }}
      animate={{ opacity: 1, y: 0, transition: { duration: 0.35, ease: EASE } }}
      exit={{ opacity: 0, transition: { duration: 0.15 } }}
      className="flex flex-wrap items-start gap-x-3 gap-y-2 rounded-xl px-2.5 py-2.5 hover:bg-fill/50 sm:flex-nowrap"
    >
      <span className="mt-0.5 shrink-0 rounded-md border border-line bg-surface px-1.5 py-0.5 text-[12px] font-semibold whitespace-nowrap text-fg-muted">
        {change.kind}
      </span>
      <div className="min-w-0 flex-1 basis-full sm:basis-0">
        <p className="text-[14px] font-medium text-fg">{change.text}</p>
        {change.note && <p className="mt-0.5 text-[12.5px] text-fg-subtle">{change.note}</p>}
        {change.applies && (
          <p className="mt-1.5 flex items-start gap-1.5 text-[12.5px] text-fg-muted">
            <Glyph d="M3 8.5 6.5 12 13 4.5" tone="text-success" />
            Applies to: {change.applies}
          </p>
        )}
        {change.notFor && (
          <p className="mt-0.5 flex items-start gap-1.5 text-[12.5px] text-fg-muted">
            <Glyph d="m4 4 8 8M12 4l-8 8" tone="text-danger" />
            Not for: {change.notFor}
          </p>
        )}
      </div>
      <div className="flex shrink-0 items-center gap-1.5">{actions}</div>
    </motion.li>
  );
}

function Glyph({ d, tone }: { d: string; tone: string }) {
  return (
    <svg
      viewBox="0 0 16 16"
      className={`mt-0.5 size-3 shrink-0 ${tone}`}
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
    >
      <path d={d} />
    </svg>
  );
}
