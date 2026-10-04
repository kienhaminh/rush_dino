"use client";

import { animate, AnimatePresence, motion, useMotionValue, useMotionValueEvent } from "motion/react";
import { useEffect, useState, type PointerEvent } from "react";
import { Slide, SlideHeader } from "./slide";
import { useActiveSlide } from "./story-store";
import { useReducedMotion } from "./use-media";

const START = 342;
const STEP = 4;
const CAP = 500;

const CW = 480;
const CH = 222;
const L = 40;
const R = 440;
const TOP = 14;
const BASE = 188;
const TICK = 250;
const HISTORY = 800;

function random(seed: number) {
  return () => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function simulate() {
  const rand = random(11);
  const resend: number[] = [];
  const ours: number[] = [];
  const summaries: number[] = [];
  let total = 2;
  let context = 2.5;
  let limit = 22;
  for (let i = 1; i <= HISTORY; i++) {
    const size = 0.55 + rand() * 1.5 + (rand() < 0.07 ? 2 + rand() * 2.5 : 0);
    total += size;
    context += size * (0.55 + rand() * 0.25);
    resend.push(total);
    ours.push(context);
    if (context > limit) {
      summaries.push(i);
      context = 5.5 + rand() * 2.5 + summaries.length * 0.35;
      limit = 19 + rand() * 7;
    }
  }
  return { resend, ours, summaries };
}

function smooth(ys: number[]) {
  const d = ys.slice(1).map((y, i) => y - ys[i]);
  const m = ys.map((_, i) => {
    if (i === 0) return d[0];
    if (i === ys.length - 1) return d[i - 1];
    return d[i - 1] * d[i] <= 0 ? 0 : (2 * d[i - 1] * d[i]) / (d[i - 1] + d[i]);
  });
  return (t: number) => {
    const x = Math.min(Math.max(t - 1, 0), ys.length - 1.0001);
    const i = Math.floor(x);
    const h = x - i;
    const h2 = h * h;
    const h3 = h2 * h;
    return (
      (2 * h3 - 3 * h2 + 1) * ys[i] + (h3 - 2 * h2 + h) * m[i] + (-2 * h3 + 3 * h2) * ys[i + 1] + (h3 - h2) * m[i + 1]
    );
  };
}

const RUN = simulate();
const FIRST = RUN.summaries[0];
const resend = smooth(RUN.resend);
const rushdino = smooth(RUN.ours);
const messagesFor = (cap: number) => 1 + Math.floor((cap - START) / STEP);
const nice = (raw: number, steps: number[]) => steps.find((s) => s >= raw) ?? steps[steps.length - 1];
const yStep = (last: number) => nice(resend(last) / 3, [10, 20, 25, 50, 100, 200, 250, 500, 1000]);
const yMaxFor = (last: number) => Math.ceil(resend(last) / yStep(last)) * yStep(last);
const ticksX = (last: number) => {
  const step = nice(last / 5, [10, 20, 25, 50, 100, 200]);
  return [1, ...Array.from({ length: Math.floor(last / step) }, (_, i) => (i + 1) * step)];
};
const ticksY = (last: number) => Array.from({ length: yMaxFor(last) / yStep(last) + 1 }, (_, i) => i * yStep(last));

type Pt = [number, number];
const f = ([x, y]: Pt) => `${x.toFixed(1)} ${y.toFixed(1)}`;

function curve(pts: Pt[]) {
  let d = `M ${f(pts[0])}`;
  for (let i = 0; i < pts.length - 1; i++) {
    const [p0, p1, p2, p3] = [pts[i - 1] ?? pts[i], pts[i], pts[i + 1], pts[i + 2] ?? pts[i + 1]];
    const c1: Pt = [p1[0] + (p2[0] - p0[0]) / 6, p1[1] + (p2[1] - p0[1]) / 6];
    const c2: Pt = [p2[0] - (p3[0] - p1[0]) / 6, p2[1] - (p3[1] - p1[1]) / 6];
    d += ` C ${f(c1)} ${f(c2)} ${f(p2)}`;
  }
  return d;
}

const k = (v: number) => `${Math.round(v)}k`;
const fade = { initial: { opacity: 0 }, animate: { opacity: 1 }, exit: { opacity: 0 }, transition: { duration: 0.4 } };

function useTween(target: number, duration: number, linear?: boolean) {
  const mv = useMotionValue(target);
  const [value, setValue] = useState(target);
  useMotionValueEvent(mv, "change", setValue);
  useEffect(() => {
    const run = animate(mv, target, linear ? { duration, ease: "linear" } : { duration, ease: [0.22, 1, 0.36, 1] });
    return () => run.stop();
  }, [mv, target, duration, linear]);
  return value;
}

export function Tokens() {
  const active = useActiveSlide() === "tokens";
  const [spent, setSpent] = useState(START);
  const [cap, setCap] = useState(CAP);
  const capped = spent >= cap;
  const shown = Math.min(spent, cap);
  const reduced = useReducedMotion();
  const last = messagesFor(cap);
  const message = reduced ? last : Math.min(last, 1 + Math.floor((spent - START) / STEP));

  useEffect(() => {
    if (!active || capped) return;
    const id = window.setInterval(() => setSpent((s) => s + STEP), TICK);
    return () => window.clearInterval(id);
  }, [active, capped]);

  return (
    <Slide id="tokens" label="Tokens">
      <SlideHeader title="Same work, fewer tokens.">
        Caching and context trimming cut what each task costs, and a daily cap keeps spending where you set it.
      </SlideHeader>

      <div className="mt-7 grid max-w-[880px] gap-4 sm:grid-cols-[300px_1fr] short:mt-5">
        <div
          className={`flex flex-col justify-between rounded-2xl border p-5 shadow-lift transition-colors duration-500 ${
            capped ? "border-attention-fill bg-attention-surface" : "border-line bg-surface"
          }`}
        >
          <div>
            <p className="text-[13px] text-fg-muted">Spent today</p>
            <p
              className={`mt-1 flex items-end font-display text-[64px] leading-none font-bold tracking-[-0.03em] tabular-nums ${
                capped ? "text-attention" : "text-fg"
              }`}
              aria-label={`$${(shown / 100).toFixed(2)}`}
            >
              <span className="mr-1 mb-1.5 text-[36px]">$</span>
              <Odometer value={`${(shown / 100).toFixed(2)}`} />
            </p>
            <p className="mt-2 text-[13px] text-fg-muted">of a ${(cap / 100).toFixed(2)} daily cap</p>
            <div className="mt-3 h-2 overflow-hidden rounded-full bg-fill-strong">
              <motion.div
                className={`h-full rounded-full ${capped ? "bg-attention-fill" : "bg-accent"}`}
                animate={{ width: `${Math.min(100, (spent / cap) * 100)}%` }}
                transition={{ duration: TICK / 1000, ease: "linear" }}
              />
            </div>
          </div>
          <div className="mt-4 flex min-h-9 items-center justify-between gap-2">
            <p
              className={`text-[13px] ${capped ? "font-semibold text-attention" : "text-fg-subtle"}`}
              aria-live="polite"
            >
              {capped ? "Paused at your cap" : "Sample numbers"}
            </p>
            {capped && (
              <button
                type="button"
                onClick={() => setCap((c) => c + 300)}
                className="h-9 rounded-lg bg-accent px-3 text-sm font-semibold text-on-accent transition-colors hover:bg-accent-hover"
              >
                Raise to ${((cap + 300) / 100).toFixed(2)}
              </button>
            )}
          </div>
        </div>

        <TokenChart upto={message} last={last} />
      </div>
    </Slide>
  );
}

function TokenChart({ upto, last }: { upto: number; last: number }) {
  const reduced = useReducedMotion();
  const [hover, setHover] = useState<number | null>(null);
  const head = useTween(upto, reduced ? 0 : TICK / 1000, true);
  const dx = useTween(last, reduced ? 0 : 0.9);
  const dy = useTween(yMaxFor(last), reduced ? 0 : 0.9);

  const px = (t: number) => L + ((t - 1) / (dx - 1)) * (R - L);
  const py = (v: number) => BASE - (v / dy) * (BASE - TOP);
  const sample = (fn: (t: number) => number): Pt[] =>
    Array.from({ length: Math.ceil(dx - 1) * 3 + 1 }, (_, i) => {
      const t = Math.min(dx, 1 + i / 3);
      return [px(t), py(fn(t))];
    });
  const resendPts = sample(resend);
  const oursPts = sample(rushdino);
  const RESEND = curve(resendPts);
  const OURS = curve(oursPts);
  const SAVED = `${RESEND} L ${curve([...oursPts].reverse()).slice(2)} Z`;
  const OURS_AREA = `${OURS} L ${px(dx)} ${BASE} L ${px(1)} ${BASE} Z`;

  const t = hover === null ? head : Math.min(hover, upto);
  const x = px(t);
  const apart = py(rushdino(t)) - py(resend(t)) > 22;
  const dip: Pt = [px(FIRST + 1), py(rushdino(FIRST + 1))];
  const savedAt = Math.max(FIRST + 8, last * 0.88);

  const track = (e: PointerEvent<SVGSVGElement>) => {
    const box = e.currentTarget.getBoundingClientRect();
    const vx = ((e.clientX - box.left) / box.width) * CW;
    setHover(Math.min(last, Math.max(1, Math.round(1 + ((vx - L) / (R - L)) * (last - 1)))));
  };

  return (
    <div className="rounded-2xl border border-line bg-surface p-4 shadow-lift sm:p-5">
      <div className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1">
        <p className="text-[14px] font-semibold text-fg">Tokens for each message in one long chat</p>
        <p className="flex items-center gap-3 text-[12px] text-fg-muted">
          <span className="flex items-center gap-1.5">
            <span className="h-[3px] w-4 rounded-full bg-accent" /> RushDino
          </span>
          <span className="flex items-center gap-1.5">
            <span className="w-4 border-t-2 border-dashed border-fg-subtle" /> Resending the whole chat
          </span>
        </p>
      </div>
      <div className="relative mt-2">
        <svg
          viewBox={`0 0 ${CW} ${CH}`}
          className="w-full touch-none overflow-visible"
          role="img"
          aria-label="Tokens per message in a long chat. RushDino stays far below resending the whole chat and drops each time older messages are summarized."
          onPointerMove={track}
          onPointerLeave={() => setHover(null)}
        >
          <defs>
            <clipPath id="token-reveal">
              <rect x={0} y={0} height={CH} width={px(head) + 3} />
            </clipPath>
            <linearGradient id="token-ours" x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="var(--accent)" stopOpacity={0.45} />
              <stop offset="100%" stopColor="var(--accent)" stopOpacity={0.04} />
            </linearGradient>
            <filter id="token-glow" x="-10%" y="-40%" width="120%" height="180%">
              <feGaussianBlur stdDeviation="3.5" />
            </filter>
          </defs>

          <AnimatePresence initial={false}>
            {ticksY(last).map((v, i) => (
              <motion.g key={`y${v}`} {...fade}>
                <line
                  x1={L}
                  x2={R}
                  y1={py(v)}
                  y2={py(v)}
                  stroke={i === 0 ? "var(--line-strong)" : "var(--line)"}
                  strokeOpacity={i === 0 ? 1 : 0.6}
                />
                <text
                  x={L - 8}
                  y={py(v) + 4}
                  fontSize={10.5}
                  textAnchor="end"
                  fill="var(--fg-subtle)"
                  fontFamily="var(--font-sans)"
                >
                  {v === 0 ? "0" : k(v)}
                </text>
              </motion.g>
            ))}
            {ticksX(last).map((m) => (
              <motion.g key={`x${m}`} {...fade}>
                <line x1={px(m)} x2={px(m)} y1={BASE} y2={BASE + 4} stroke="var(--line-strong)" />
                <text
                  x={px(m)}
                  y={BASE + 17}
                  fontSize={10.5}
                  textAnchor="middle"
                  fill="var(--fg-subtle)"
                  fontFamily="var(--font-sans)"
                >
                  {m}
                </text>
              </motion.g>
            ))}
          </AnimatePresence>
          <text x={R} y={CH - 1} fontSize={10.5} textAnchor="end" fill="var(--fg-subtle)" fontFamily="var(--font-sans)">
            Message in the chat
          </text>

          <g clipPath="url(#token-reveal)">
            <path d={SAVED} fill="var(--accent)" fillOpacity={0.08} />
            <path d={OURS_AREA} fill="url(#token-ours)" />
            <path
              d={RESEND}
              fill="none"
              stroke="var(--fg-subtle)"
              strokeWidth={2}
              strokeDasharray="5 5"
              strokeLinecap="round"
            />
            <path
              d={OURS}
              fill="none"
              stroke="var(--accent)"
              strokeWidth={6}
              strokeOpacity={0.35}
              filter="url(#token-glow)"
            />
            <path
              d={OURS}
              fill="none"
              stroke="var(--accent)"
              strokeWidth={2.75}
              strokeLinecap="round"
              strokeLinejoin="round"
            />
          </g>
          <AnimatePresence initial={false}>
            {ticksX(last)
              .slice(1)
              .filter((m) => m <= upto)
              .map((m) => (
                <motion.circle
                  key={m}
                  initial={{ r: 0 }}
                  animate={{ r: 3 }}
                  exit={{ r: 0 }}
                  transition={{ type: "spring", stiffness: 500, damping: 18 }}
                  cx={px(m)}
                  cy={py(rushdino(m))}
                  fill="var(--surface)"
                  stroke="var(--accent)"
                  strokeWidth={1.75}
                />
              ))}
            {upto >= savedAt + 1 && (
              <motion.text
                key="saved"
                {...fade}
                x={px(savedAt)}
                y={py((resend(savedAt) + rushdino(savedAt)) / 2) + 4}
                fontSize={12}
                fontWeight={600}
                textAnchor="middle"
                fill="var(--accent-text)"
                fontFamily="var(--font-sans)"
              >
                Saved
              </motion.text>
            )}
            {upto >= FIRST + 1 && last <= messagesFor(CAP) && (
              <motion.g key="summary" {...fade}>
                <line x1={dip[0]} x2={dip[0]} y1={dip[1] + 6} y2={BASE - 20} stroke="var(--fg-subtle)" />
                <text
                  x={dip[0]}
                  y={BASE - 8}
                  fontSize={10.5}
                  textAnchor="middle"
                  fill="var(--fg-muted)"
                  fontFamily="var(--font-sans)"
                >
                  Older messages summarized
                </text>
              </motion.g>
            )}
          </AnimatePresence>

          {hover === null ? (
            <>
              <text
                x={x + 8}
                y={py(resend(t)) + (apart ? 4 : -7)}
                fontSize={11.5}
                fill="var(--fg-muted)"
                fontFamily="var(--font-sans)"
              >
                {k(resend(t))}
              </text>
              <text
                x={x + 8}
                y={py(rushdino(t)) + (apart ? 4 : 15)}
                fontSize={11.5}
                fontWeight={700}
                fill="var(--accent-text)"
                fontFamily="var(--font-sans)"
              >
                {k(rushdino(t))}
              </text>
            </>
          ) : (
            <line x1={x} x2={x} y1={TOP} y2={BASE} stroke="var(--fg-muted)" strokeOpacity={0.5} strokeDasharray="2 3" />
          )}
          <circle cx={x} cy={py(resend(t))} r={4} fill="var(--surface)" stroke="var(--fg-subtle)" strokeWidth={2} />
          <circle cx={x} cy={py(rushdino(t))} r={4.5} fill="var(--accent)" stroke="var(--surface)" strokeWidth={2} />
        </svg>

        {hover !== null && (
          <div
            className="pointer-events-none absolute top-1 w-max rounded-xl border border-line-strong bg-surface-raised px-3 py-2 text-[12px] shadow-lift"
            style={{
              left: `${(x / CW) * 100}%`,
              transform: `translateX(${x > (L + R) / 2 ? "calc(-100% - 12px)" : "12px"})`,
            }}
          >
            <p className="font-semibold text-fg">Message {Math.round(t)}</p>
            <p className="mt-1 flex items-center justify-between gap-4 text-fg-muted">
              <span className="flex items-center gap-1.5">
                <span className="size-2 rounded-full bg-accent" /> RushDino
              </span>
              <span className="font-semibold text-fg tabular-nums">{k(rushdino(t))}</span>
            </p>
            <p className="flex items-center justify-between gap-4 text-fg-muted">
              <span className="flex items-center gap-1.5">
                <span className="size-2 rounded-full border-2 border-fg-subtle" /> Resending
              </span>
              <span className="tabular-nums">{k(resend(t))}</span>
            </p>
          </div>
        )}
      </div>
    </div>
  );
}

function Odometer({ value }: { value: string }) {
  return (
    <span className="inline-flex">
      {value.split("").map((ch, i) =>
        /\d/.test(ch) ? (
          <span
            key={i}
            className="relative inline-block h-[1.05em] w-[0.6em] overflow-hidden align-bottom [mask-image:linear-gradient(transparent,black_14%,black_86%,transparent)]"
          >
            <span
              className="absolute inset-x-0 top-0 flex flex-col transition-transform duration-[220ms] ease-[cubic-bezier(0.2,0.8,0.2,1)] motion-reduce:transition-none"
              style={{ transform: `translateY(-${Number(ch) * 1.05}em)` }}
            >
              {Array.from({ length: 10 }, (_, d) => (
                <span key={d} className="flex h-[1.05em] items-center justify-center leading-none">
                  {d}
                </span>
              ))}
            </span>
          </span>
        ) : (
          <span key={i}>{ch}</span>
        ),
      )}
    </span>
  );
}
