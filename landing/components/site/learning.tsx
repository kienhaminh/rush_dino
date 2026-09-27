"use client";

import { AnimatePresence, motion, type Variants } from "motion/react";
import { useState } from "react";
import { Soon } from "./soon";
import { EASE, Slide, SlideHeader } from "./slide";

const VARIANTS = [
  {
    id: "A",
    name: "Current research skill",
    tokens: 2140,
    seconds: 41,
    output: [
      "Acme is a well-known brand, but it ships slowly. I read five sources on it, including its changelog, two reviews and",
    ],
  },
  {
    id: "B",
    name: "New research skill",
    tokens: 1610,
    seconds: 33,
    output: ["Acme: strong brand, ships slowly", "Globex: cheapest, weak support", "Initech: fast, few integrations"],
  },
] as const;

type Pick = (typeof VARIANTS)[number]["id"];

const MAX_TOKENS = 2400;
const MAX_SECONDS = 48;

const grow: Variants = {
  off: { width: "0%", transition: { duration: 0.1 } },
  on: ({ i, width }: { i: number; width: number }) => ({
    width: `${width}%`,
    transition: { duration: 1.3, ease: EASE, delay: 0.4 + i * 0.12 },
  }),
};

export function Learning() {
  const [kept, setKept] = useState<Pick | null>(null);

  return (
    <Slide id="learning" label="Learning">
      <SlideHeader title="Gets better as you use it.">
        It learns from each day&apos;s work <Soon className="mx-0.5 -translate-y-px" />. Curious whether a change helps?
        Try two versions side by side and keep the better one.
      </SlideHeader>

      <div className="mt-7 max-w-[880px] short:mt-5">
        <div className="flex items-start gap-3 text-[14px]">
          <span className="mt-0.5 shrink-0 rounded-md border border-line bg-surface px-1.5 py-0.5 text-[12px] font-semibold text-fg-muted">
            Today
          </span>
          <p className="text-fg-muted">
            <span className="text-fg">Learned: you like bullet summaries, so they&apos;re the default now.</span> <Soon />
          </p>
        </div>

        <div className="mt-4 overflow-hidden rounded-2xl border border-line bg-surface shadow-lift">
          <div className="flex items-center gap-2 border-b border-line bg-surface-sunken px-4 py-2.5 text-[13px]">
            <span className="text-fg-subtle">Same request</span>
            <span className="font-medium text-fg">Research three competitors</span>
            <span className="ml-auto text-fg-subtle">Sample run</span>
          </div>
          <div className="grid sm:grid-cols-2">
            {VARIANTS.map((v, i) => {
              const inUse = kept === v.id;
              const dimmed = kept !== null && !inUse;
              return (
                <div
                  key={v.id}
                  className={`flex flex-col p-4 transition-opacity duration-300 ${i === 0 ? "border-b border-line sm:border-r sm:border-b-0" : ""} ${
                    dimmed ? "opacity-45" : ""
                  }`}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="flex items-center gap-2">
                      <span
                        className={`flex size-6 items-center justify-center rounded-md text-[12px] font-bold ${
                          inUse ? "bg-success text-canvas" : "bg-fill-strong text-fg"
                        }`}
                      >
                        {v.id}
                      </span>
                      <span className="text-[14px] font-semibold text-fg">{v.name}</span>
                    </span>
                    {inUse && <span className="text-[12px] font-medium text-success">In use</span>}
                  </div>

                  <div className="relative mt-3 hidden h-[76px] overflow-hidden text-[13.5px] leading-relaxed text-fg-muted sm:block">
                    {v.id === "A" ? (
                      <p>{v.output[0]}</p>
                    ) : (
                      <ul className="flex flex-col gap-0.5">
                        {v.output.map((line) => (
                          <li key={line} className="flex gap-2">
                            <span className="mt-[9px] size-1 shrink-0 rounded-full bg-fg-subtle" />
                            <span className="text-fg">{line}</span>
                          </li>
                        ))}
                      </ul>
                    )}
                    {v.id === "A" && <span className="absolute inset-x-0 bottom-0 h-8 bg-gradient-to-t from-surface" />}
                  </div>

                  <Meter label="Tokens" value={v.tokens.toLocaleString("en-US")} width={(v.tokens / MAX_TOKENS) * 100} i={i * 2} />
                  <Meter label="Time" value={`${v.seconds} s`} width={(v.seconds / MAX_SECONDS) * 100} i={i * 2 + 1} />

                  <button
                    type="button"
                    disabled={kept !== null}
                    onClick={() => setKept(v.id)}
                    className="mt-4 h-9 self-start rounded-lg border border-line-strong bg-surface-raised px-3.5 text-sm font-semibold text-fg transition-colors hover:border-fg disabled:pointer-events-none disabled:opacity-0"
                  >
                    Keep {v.id}
                  </button>
                </div>
              );
            })}
          </div>
          <AnimatePresence initial={false}>
            {kept && (
              <motion.div
                initial={{ height: 0, opacity: 0 }}
                animate={{ height: "auto", opacity: 1 }}
                exit={{ height: 0, opacity: 0 }}
                transition={{ duration: 0.3, ease: EASE }}
                className="overflow-hidden border-t border-line bg-surface-sunken"
              >
                <p className="flex items-center gap-3 px-4 py-2.5 text-sm" aria-live="polite">
                  <span className="font-semibold text-success">Variant {kept} is in use now.</span>
                  <button type="button" onClick={() => setKept(null)} className="font-medium text-accent-text hover:underline">
                    Undo
                  </button>
                </p>
              </motion.div>
            )}
          </AnimatePresence>
        </div>
      </div>
    </Slide>
  );
}

function Meter({ label, value, width, i }: { label: string; value: string; width: number; i: number }) {
  return (
    <div className="mt-2.5">
      <div className="flex items-baseline justify-between text-[12px]">
        <span className="text-fg-subtle">{label}</span>
        <span className="font-semibold text-fg tabular-nums">{value}</span>
      </div>
      <div className="mt-1 h-2 overflow-hidden rounded-full bg-fill">
        <motion.div variants={grow} custom={{ i, width }} className="h-full rounded-full bg-accent" />
      </div>
    </div>
  );
}
