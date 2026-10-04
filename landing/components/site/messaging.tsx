"use client";

import { AnimatePresence, motion, useMotionValue, useSpring, useTransform, type MotionValue } from "motion/react";
import Image from "next/image";
import { useEffect, useState, type PointerEvent } from "react";
import { Soon } from "./soon";
import { EASE, Slide, SlideHeader } from "./slide";
import { useActiveSlide } from "./story-store";
import { useMedia, useReducedMotion } from "./use-media";

const MESSAGES = [
  { from: "you", text: "Sum up this week's launch notes?", time: "10:24", at: 1, read: 2 },
  { from: "bot", text: "Copy's done, two checklist items left, and launch is still Friday.", time: "10:24", at: 3 },
  { from: "you", text: "What's left on the checklist?", time: "10:25", at: 4, read: 5 },
  { from: "bot", text: "Final review, then the announcement post.", time: "10:25", at: 6 },
] as const;

const TYPING = [2, 5];
const LAST = 6;
const HOLD: Record<number, number> = { 0: 600, 1: 600, 2: 900, 3: 1200, 4: 600, 5: 800 };
const BAND = "linear-gradient(90deg,#2a2b30,#4a4b52 45%,#1e1f24)";
const DEPTH = 12;

const CHANNELS = [
  { name: "Telegram", mark: "T", color: "#2AABEE" },
  { name: "WhatsApp", mark: "W", color: "#25D366" },
];

export function Messaging() {
  const active = useActiveSlide() === "messaging";
  const px = useMotionValue(0);
  const py = useMotionValue(0);
  const track = (e: PointerEvent<HTMLDivElement>) => {
    const box = e.currentTarget.getBoundingClientRect();
    px.set(((e.clientX - box.left) / box.width) * 2 - 1);
    py.set(((e.clientY - box.top) / box.height) * 2 - 1);
  };
  return (
    <Slide id="messaging" label="Messaging">
      <div
        className="grid max-w-[900px] items-center gap-5 md:grid-cols-[1fr_260px] md:gap-14"
        onPointerMove={track}
        onPointerLeave={() => {
          px.set(0);
          py.set(0);
        }}
      >
        <div>
          <SlideHeader
            title={
              <>
                Message it from{" "}
                <span className="whitespace-nowrap">
                  anywhere. <Soon className="ml-1 -translate-y-2 align-middle" />
                </span>
              </>
            }
          >
            Send a task from Telegram or WhatsApp and get the answer back in the same chat.
          </SlideHeader>
          <ul className="mt-5 flex flex-col gap-2 md:mt-6">
            {CHANNELS.map((c) => (
              <li
                key={c.name}
                className="flex max-w-[320px] items-center gap-3 rounded-xl border border-line bg-surface/80 px-3 py-2.5 shadow-lift"
              >
                <span
                  aria-hidden
                  className="flex size-8 items-center justify-center rounded-lg text-sm font-bold text-white"
                  style={{ background: c.color }}
                >
                  {c.mark}
                </span>
                <span className="flex-1 text-[15px] font-semibold text-fg">{c.name}</span>
                <span className="text-[13px] text-fg-subtle">coming soon</span>
              </li>
            ))}
          </ul>
        </div>
        <div className="relative mx-auto [perspective:1400px]">
          <span
            aria-hidden
            className="absolute -inset-6 rounded-full opacity-40"
            style={{ background: "radial-gradient(closest-side, var(--glow), transparent)" }}
          />
          <Phone running={active} px={px} py={py} />
        </div>
      </div>
    </Slide>
  );
}

function Phone({ running, px, py }: { running: boolean; px: MotionValue<number>; py: MotionValue<number> }) {
  const reduced = useReducedMotion();
  const wide = useMedia("(min-width: 768px)");
  const tilt = wide && !reduced;
  const rotateY = useSpring(
    useTransform(px, (v) => (tilt ? -18 + v * 8 : 0)),
    { stiffness: 90, damping: 16 },
  );
  const rotateX = useSpring(
    useTransform(py, (v) => (tilt ? 4 - v * 6 : 0)),
    { stiffness: 90, damping: 16 },
  );
  const [phase, setPhase] = useState(0);
  const view = reduced ? LAST : phase;

  useEffect(() => {
    if (reduced || (running && phase >= LAST) || (!running && phase === 0)) return;
    const id = window.setTimeout(() => setPhase(running ? phase + 1 : 0), running ? HOLD[phase] : 900);
    return () => window.clearTimeout(id);
  }, [running, reduced, phase]);

  return (
    <motion.div
      className="relative w-[168px] [transform-style:preserve-3d] md:w-[208px] short:w-[200px]"
      animate={reduced || !running ? { y: 0 } : { y: [0, -8, 0] }}
      transition={reduced || !running ? { duration: 0.4 } : { duration: 6, repeat: Infinity, ease: "easeInOut" }}
    >
      <motion.div className="relative [transform-style:preserve-3d]" style={{ rotateY, rotateX }}>
        {Array.from({ length: DEPTH }, (_, i) => (
          <span
            key={i}
            aria-hidden
            className="absolute inset-0 rounded-[34px]"
            style={{
              transform: `translateZ(${-(i + 1) * 1.6}px)`,
              background: i === DEPTH - 1 ? "#0b0c10" : "linear-gradient(90deg,#2c2d33,#4a4b52 60%,#8a8b94)",
            }}
          />
        ))}
        <Button side="right" top={80} height={32} />
        <Button side="left" top={72} height={15} />
        <Button side="left" top={101} height={30} />
        <Button side="left" top={140} height={30} />
        <AnimatePresence>
          {TYPING.includes(view) && (
            <motion.span
              key="working"
              initial={{ opacity: 0, scale: 0.9 }}
              animate={{ opacity: 1, scale: 1 }}
              exit={{ opacity: 0, scale: 0.9 }}
              transition={{ duration: 0.3, ease: EASE }}
              className="absolute top-[58%] -left-[118px] z-10 hidden items-center gap-2 rounded-full border border-line bg-surface px-3 py-1.5 text-[12px] font-medium whitespace-nowrap text-fg shadow-lift md:flex"
              style={{ z: 40 }}
            >
              <span className="size-3 animate-spin rounded-full border-2 border-accent/25 border-t-accent motion-reduce:animate-none" />
              Working on your Mac
            </motion.span>
          )}
        </AnimatePresence>
        <div
          className="relative rounded-[34px] p-[2px] shadow-[inset_0_0_0_1px_rgb(255_255_255/0.14),0_0_0_1px_rgb(0_0_0/0.6),0_30px_60px_-28px_rgb(15_16_40/0.55),0_10px_24px_-14px_rgb(0_0_0/0.35)] dark:shadow-[inset_0_0_0_1px_rgb(255_255_255/0.14),0_0_0_1px_rgb(0_0_0/0.6),0_30px_60px_-28px_rgb(0_0_0/0.7),0_10px_24px_-14px_rgb(0_0_0/0.35)]"
          style={{ background: BAND }}
        >
          <div className="rounded-[32px] bg-[#050507] p-[4px]">
            <div className="relative flex aspect-[9/19.5] w-full flex-col overflow-hidden rounded-[27px] bg-surface-sunken">
              <StatusBar />
              <span
                aria-hidden
                className="absolute top-[6px] left-1/2 z-10 h-[18px] w-[62px] -translate-x-1/2 rounded-full bg-[#050507]"
              />

              <div className="flex h-[39px] shrink-0 items-center gap-1.5 border-b border-line bg-surface px-2">
                <svg
                  viewBox="0 0 16 16"
                  className="size-4 text-accent"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="2"
                  strokeLinecap="round"
                  strokeLinejoin="round"
                  aria-hidden
                >
                  <path d="M10 3 5 8l5 5" />
                </svg>
                <span className="flex-1 text-center leading-tight">
                  <span className="block text-[13px] font-semibold text-fg">RushDino</span>
                  <span className="block text-[10.5px] text-fg-subtle">bot</span>
                </span>
                <Image src="/app-icon.png" alt="" width={26} height={26} className="size-[26px] rounded-full" />
              </div>

              <div className="relative flex min-h-0 flex-1 flex-col justify-end gap-1.5 overflow-hidden bg-[linear-gradient(160deg,transparent,color-mix(in_srgb,var(--accent)_6%,transparent))] px-2 pt-2 pb-2 [mask-image:linear-gradient(transparent,black_18px)]">
                <span className="mx-auto mb-auto rounded-full bg-fill px-2 py-0.5 text-[10px] text-fg-muted">
                  Today
                </span>
                <AnimatePresence initial={false} mode="popLayout">
                  {MESSAGES.filter((m) => view >= m.at).map((m) => (
                    <motion.div
                      key={m.text}
                      layout="position"
                      initial={{ opacity: 0, y: 6 }}
                      animate={{ opacity: 1, y: 0 }}
                      exit={{ opacity: 0, transition: { duration: 0.15 } }}
                      transition={{ duration: 0.28, ease: EASE }}
                      className={`max-w-[78%] shrink-0 rounded-2xl px-[9px] pt-[6px] pb-[4px] text-[11px] leading-[1.35] md:px-[10px] md:pt-[7px] md:pb-[5px] md:text-[12.5px] ${
                        m.from === "you"
                          ? "ml-auto rounded-br-[4px] bg-accent-surface text-fg"
                          : "mr-auto rounded-bl-[4px] bg-surface text-fg shadow-sm"
                      }`}
                    >
                      {m.text}
                      <span className="ml-1.5 inline-flex translate-y-[2px] items-center gap-0.5 align-bottom text-[9.5px] whitespace-nowrap opacity-70">
                        {m.time}
                        {m.from === "you" && <Ticks double={view >= m.read} />}
                      </span>
                    </motion.div>
                  ))}
                  {TYPING.includes(view) && (
                    <motion.div
                      key={`typing-${view}`}
                      layout="position"
                      initial={{ opacity: 0, y: 6 }}
                      animate={{ opacity: 1, y: 0 }}
                      exit={{ opacity: 0, transition: { duration: 0.15 } }}
                      transition={{ duration: 0.28, ease: EASE }}
                      className="mr-auto flex h-[26px] shrink-0 items-center gap-1 rounded-2xl rounded-bl-[4px] bg-surface px-3 shadow-sm md:h-[30px]"
                      aria-hidden
                    >
                      {[0, 1, 2].map((i) => (
                        <motion.span
                          key={i}
                          className="size-1.5 rounded-full bg-fg-subtle"
                          animate={{ y: [0, -2.5, 0], opacity: [0.4, 1, 0.4] }}
                          transition={{ duration: 0.9, repeat: Infinity, delay: i * 0.15 }}
                        />
                      ))}
                    </motion.div>
                  )}
                </AnimatePresence>
              </div>

              <div className="flex shrink-0 items-center gap-1.5 bg-surface px-2 pt-1.5 pb-[18px]">
                <svg
                  viewBox="0 0 16 16"
                  className="size-4 shrink-0 text-fg-subtle"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="1.4"
                  strokeLinecap="round"
                  aria-hidden
                >
                  <path d="M10.5 5.5 6 10a1.4 1.4 0 0 0 2 2l5-5a2.8 2.8 0 0 0-4-4L3.8 8.2a4.2 4.2 0 0 0 6 6L13 11" />
                </svg>
                <span className="flex h-7 min-w-0 flex-1 items-center rounded-full border border-line bg-surface-sunken px-2.5 text-[11px] text-fg-subtle md:text-[12.5px]">
                  Message
                </span>
                <svg
                  viewBox="0 0 16 16"
                  className="size-4 shrink-0 text-fg-subtle"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="1.4"
                  strokeLinecap="round"
                  aria-hidden
                >
                  <rect x="5.5" y="2" width="5" height="8" rx="2.5" />
                  <path d="M3.5 8a4.5 4.5 0 0 0 9 0M8 12.5V14" />
                </svg>
              </div>
              <span
                aria-hidden
                className="absolute bottom-[4px] left-1/2 h-[3px] w-[67px] -translate-x-1/2 rounded-full bg-fg/80"
              />
              <span
                aria-hidden
                className="pointer-events-none absolute inset-0 rounded-[27px] bg-[linear-gradient(115deg,rgb(255_255_255/0.08),rgb(255_255_255/0.02)_28%,transparent_45%)] dark:bg-[linear-gradient(115deg,rgb(255_255_255/0.14),rgb(255_255_255/0.04)_28%,transparent_45%)]"
              />
            </div>
          </div>
        </div>
      </motion.div>
    </motion.div>
  );
}

function StatusBar() {
  return (
    <div className="flex h-[27px] shrink-0 items-center justify-between bg-surface px-[14px] pt-0.5 text-fg">
      <span className="text-[10.5px] font-semibold tabular-nums">9:41</span>
      <span className="flex shrink-0 items-center gap-1" aria-hidden>
        <svg viewBox="0 0 12 10" className="h-[8px] w-[11px]" fill="currentColor">
          <rect x="0" y="7" width="2" height="3" rx="0.5" />
          <rect x="3.3" y="5" width="2" height="5" rx="0.5" />
          <rect x="6.6" y="3" width="2" height="7" rx="0.5" />
          <rect x="9.9" y="0.5" width="2" height="9.5" rx="0.5" opacity="0.3" />
        </svg>
        <svg
          viewBox="0 0 12 10"
          className="h-[8px] w-[11px]"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.4"
          strokeLinecap="round"
        >
          <path d="M1 3.8a7 7 0 0 1 10 0M2.8 5.8a4.4 4.4 0 0 1 6.4 0" />
          <circle cx="6" cy="8.4" r="0.9" fill="currentColor" stroke="none" />
        </svg>
        <svg viewBox="0 0 16 8" className="h-[7px] w-[15px]" fill="none">
          <rect x="0.5" y="0.5" width="12.5" height="7" rx="2" stroke="currentColor" opacity="0.45" />
          <rect x="2" y="2" width="8" height="4" rx="1" fill="currentColor" />
          <path d="M14.5 2.8v2.4" stroke="currentColor" strokeLinecap="round" opacity="0.45" />
        </svg>
      </span>
    </div>
  );
}

function Ticks({ double }: { double: boolean }) {
  return (
    <svg
      viewBox="0 0 14 10"
      className="h-[8px] w-[11px]"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-label={double ? "read" : "sent"}
    >
      <path d="m1 5.5 2.5 2.5L8.5 2" />
      {double && <path d="m6.5 7.5.5.5 5-6" />}
    </svg>
  );
}

function Button({ side, top, height }: { side: "left" | "right"; top: number; height: number }) {
  return (
    <span
      aria-hidden
      className={`absolute w-[3px] ${side === "left" ? "-left-[2.5px] rounded-l-sm" : "-right-[2.5px] rounded-r-sm"}`}
      style={{ top, height, background: BAND }}
    />
  );
}
