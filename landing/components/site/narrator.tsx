"use client";

import { AnimatePresence, motion } from "motion/react";
import { useEffect, useEffectEvent, useState } from "react";
import { Mascot } from "./mascot";
import { useMedia, useReducedMotion } from "./use-media";
import { EASE } from "./slide";
import { SLIDES, slideIndex } from "./slides";
import { goToSlide, useActiveSlide } from "./story-store";

const TICK = 18;
const LEAD = 16;

/** Rex, bottom right, narrating the active slide one idea at a time. */
export function Narrator() {
  const active = useActiveSlide();
  const index = slideIndex(active);
  const compact = useMedia("(max-width: 1279px)");
  const [muted, setMuted] = useState(false);
  const [collapsedFor, setCollapsedFor] = useState<string | null>(null);
  const [replays, setReplays] = useState(0);
  const note = `${active}-${replays}`;
  const open = !muted && collapsedFor !== note;
  const next = SLIDES[index + 1];

  const poke = () => {
    if (compact && open) {
      setCollapsedFor(note);
      return;
    }
    setMuted(false);
    setCollapsedFor(null);
    setReplays((n) => n + 1);
  };

  return (
    <aside
      aria-label="Rex, your guide"
      className="pointer-events-none fixed right-2 bottom-2 z-40 flex flex-row items-end gap-1.5 sm:right-4 sm:bottom-3 xl:right-5 xl:bottom-4 xl:flex-col xl:gap-0"
    >
      <AnimatePresence>
        {open && (
          <motion.div
            key="notes"
            initial={{ opacity: 0, y: 10, scale: 0.96 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: 8, scale: 0.97 }}
            transition={{ duration: 0.25, ease: EASE }}
            style={{ transformOrigin: "100% 100%" }}
            className="pointer-events-auto mb-1 w-[calc(100vw-90px)] sm:w-[300px] xl:mr-[42px] xl:w-[260px] min-[1440px]:w-[300px]"
          >
            <Notes
              key={note}
              lines={SLIDES[index].narration}
              next={next ? { id: next.id, label: next.label } : null}
              onClose={() => setMuted(true)}
            />
          </motion.div>
        )}
      </AnimatePresence>
      <Mascot
        size={124}
        hop={index * 100 + replays}
        label={open ? (compact ? "Hide Rex's notes" : "Rex, your guide: start this note again") : "Show Rex's notes"}
        expanded={open}
        onClick={poke}
        className="pointer-events-auto !size-16 sm:!size-[88px] xl:!size-[124px]"
      />
    </aside>
  );
}

type NotesProps = {
  lines: string[];
  next: { id: string; label: string } | null;
  onClose: () => void;
};

function Notes({ lines, next, onClose }: NotesProps) {
  const reduced = useReducedMotion();
  const [page, setPage] = useState(0);
  const [reached, setReached] = useState(0);
  const [typed, setTyped] = useState(-LEAD);
  const chars = Array.from(lines[page]);
  const streaming = !reduced && page === reached && typed < chars.length;
  const last = page === lines.length - 1;

  useEffect(() => {
    if (!streaming) return;
    const id = window.setInterval(() => setTyped((n) => n + 1), TICK);
    return () => window.clearInterval(id);
  }, [streaming]);

  const back = () => setPage((p) => Math.max(0, p - 1));
  const forward = () => {
    if (streaming) setTyped(chars.length);
    else if (!last) {
      if (page === reached) {
        setReached(page + 1);
        setTyped(0);
      }
      setPage(page + 1);
    } else goToSlide(next ? next.id : SLIDES[0].id);
  };

  const onKey = useEffectEvent((e: KeyboardEvent) => {
    if (e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return;
    if (e.target instanceof Element && e.target.closest("input, textarea, select, [contenteditable='true']")) return;
    if (e.key === "ArrowRight") forward();
    else if (e.key === "ArrowLeft") back();
    else return;
    e.preventDefault();
  });

  useEffect(() => {
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <div className="relative rounded-[var(--radius-lg)] rounded-br-[4px] border border-line bg-surface-raised px-3 pt-2 pb-1.5 shadow-card sm:px-3.5 sm:pt-2.5 sm:pb-2">
      <button
        type="button"
        onClick={onClose}
        aria-label="Hide Rex's notes"
        className="absolute -top-2.5 -right-2.5 flex size-6 items-center justify-center rounded-full border border-line bg-surface-raised text-fg-subtle shadow-card transition-colors hover:bg-fill hover:text-fg"
      >
        <svg viewBox="0 0 16 16" className="size-3" aria-hidden>
          <path d="M4 4l8 8M12 4l-8 8" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" />
        </svg>
      </button>

      <motion.p
        key={page}
        initial={{ opacity: 0 }}
        animate={{ opacity: 1 }}
        transition={{ duration: 0.2 }}
        onClick={() => streaming && setTyped(chars.length)}
        aria-hidden
        className="grid pr-1 text-[13px] leading-snug text-fg sm:text-[14px]"
      >
        <span className="invisible col-start-1 row-start-1">{lines[page]}</span>
        <span className="col-start-1 row-start-1">
          {streaming ? chars.slice(0, Math.max(0, typed)).join("") : lines[page]}
          {streaming && (
            <span className="relative">
              <span className="caret absolute top-[0.1em] left-0.5 h-[1.1em] w-[2px] rounded-full bg-accent" />
            </span>
          )}
        </span>
      </motion.p>
      <p className="sr-only" aria-live="polite">
        {lines[page]}
      </p>

      <div className="mt-1.5 flex items-center justify-between gap-2 sm:mt-2">
        <span aria-hidden className="flex items-center gap-1">
          {lines.map((line, i) => (
            <span
              key={line}
              className={`h-1.5 rounded-full transition-all duration-300 ${i === page ? "w-4 bg-accent" : "w-1.5 bg-fill-strong"}`}
            />
          ))}
        </span>
        <span className="sr-only">
          Point {page + 1} of {lines.length}
        </span>
        <span className="flex items-center gap-1">
          <button
            type="button"
            onClick={back}
            disabled={page === 0}
            aria-label="Previous point"
            className="flex size-6 items-center justify-center rounded-full text-fg-muted transition-colors hover:bg-fill hover:text-fg disabled:pointer-events-none disabled:opacity-30 sm:size-7"
          >
            <Chevron flip />
          </button>
          {last ? (
            <button
              type="button"
              onClick={forward}
              className="h-6 rounded-full bg-accent px-2.5 text-xs font-medium text-on-accent transition-colors hover:bg-accent-hover sm:h-7 sm:px-3"
            >
              {next ? `Next: ${next.label} ↓` : "Back to top ↑"}
            </button>
          ) : (
            <button
              type="button"
              onClick={forward}
              aria-label="Next point"
              className="flex size-6 items-center justify-center rounded-full bg-accent-surface text-accent-text transition-colors hover:bg-accent hover:text-on-accent sm:size-7"
            >
              <Chevron />
            </button>
          )}
        </span>
      </div>
    </div>
  );
}

function Chevron({ flip }: { flip?: boolean }) {
  return (
    <svg viewBox="0 0 16 16" className={`size-4 ${flip ? "rotate-180" : ""}`} aria-hidden>
      <path d="M6 3.5 10.5 8 6 12.5" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}
