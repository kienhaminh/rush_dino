"use client";

import { motion } from "motion/react";
import Image from "next/image";
import { useState, type CSSProperties } from "react";
import { Slide, SlideHeader } from "./slide";
import { useReducedMotion } from "./use-media";

const VW = 880;
const VH = 200;
const HOME = { x: 120, y: 150 };

const TIERS = [
  { name: "fast", job: "simple work" },
  { name: "balanced", job: "ordinary work" },
  { name: "deep", job: "hard problems" },
];
const SOCKETS = [
  { name: "ChatGPT", note: "sign in", x: 380 },
  { name: "API key", note: "OpenAI", x: 520 },
];
const SOCKET_Y = 92;

const pct = (x: number, y: number) => ({ left: `${(x / VW) * 100}%`, top: `${(y / VH) * 100}%` });
const cable = (x: number, y: number, sag: number) =>
  `M ${HOME.x} ${HOME.y} C ${HOME.x + 60} ${HOME.y + sag}, ${x - 70} ${y + sag}, ${x} ${y}`;

export function Models() {
  const reduced = useReducedMotion();
  const [socket, setSocket] = useState(0);
  const current = SOCKETS[socket];

  return (
    <Slide id="models" label="Models">
      <SlideHeader title="Bring your own account.">
        Main runs on OpenAI: sign in with your ChatGPT account or use an API key. There&apos;s no model picker.
        RushDino chooses the model, and Main picks a tier for each job it hands to a teammate.
      </SlideHeader>

      <div className="mt-7 max-w-[880px] short:mt-5">
        <div
          className="relative hidden overflow-hidden rounded-[22px] border border-line-strong shadow-lift sm:block"
          style={{
            aspectRatio: `${VW} / ${VH}`,
            background:
              "linear-gradient(180deg, color-mix(in srgb, var(--surface-raised) 92%, var(--fg)), var(--surface-sunken)), var(--surface)",
          }}
        >
          <div
            aria-hidden
            className="absolute inset-0 opacity-40"
            style={{ backgroundImage: "radial-gradient(var(--line-strong) 1px, transparent 1.2px)", backgroundSize: "14px 14px" }}
          />
          <svg viewBox={`0 0 ${VW} ${VH}`} className="absolute inset-0 h-full w-full" aria-hidden>
            <defs>
              <filter id="cable-shadow" x="-10%" y="-10%" width="120%" height="140%">
                <feDropShadow dx="0" dy="6" stdDeviation="5" floodOpacity="0.28" />
              </filter>
            </defs>
            <Cable d={cable(current.x, SOCKET_Y + 15, 30)} reduced={reduced} />
          </svg>

          <div className="absolute flex -translate-x-1/2 -translate-y-1/2 flex-col items-center" style={pct(HOME.x, 84)}>
            <Image src="/app-icon.png" alt="" width={52} height={52} className="size-[52px] rounded-2xl shadow-lift" />
            <span className="mt-1.5 text-[13px] font-semibold text-fg">RushDino</span>
          </div>
          <Jack style={pct(HOME.x, HOME.y)} lit />

          {SOCKETS.map((p, i) => (
            <button
              key={p.name}
              type="button"
              aria-pressed={socket === i}
              aria-label={`Plug into ${p.name}`}
              onClick={() => setSocket(i)}
              className="group absolute flex -translate-x-1/2 flex-col items-center"
              style={{ ...pct(p.x, SOCKET_Y - 58) }}
            >
              <span className="flex items-center gap-1.5 text-[14px] font-semibold text-fg">
                <span
                  className={`size-2 rounded-full transition-[background-color,box-shadow] duration-300 ${
                    socket === i ? "bg-accent shadow-[0_0_10px_2px_var(--glow)]" : "bg-fill-strong"
                  }`}
                />
                {p.name}
              </span>
              <span className="text-[12px] text-fg-subtle">{p.note}</span>
              <span className="mt-2">
                <Jack lit={socket === i} hover />
              </span>
            </button>
          ))}

          <div
            className="absolute w-[25%] -translate-y-1/2 rounded-xl border border-line-strong bg-[#0d1024] px-3 py-2.5 text-left shadow-[inset_0_2px_8px_rgb(0_0_0/0.5)]"
            style={pct(640, SOCKET_Y)}
          >
            <p className="text-[11px] text-[#8f9bff]/70">Tier Main picks for a job</p>
            <ul className="mt-1.5 flex flex-col gap-1">
              {TIERS.map((tier) => (
                <li key={tier.name} className="flex items-baseline justify-between gap-2">
                  <span className="font-mono text-[12.5px] font-semibold text-[#b9c2ff] [text-shadow:0_0_10px_rgb(146_158_254/0.6)]">
                    {tier.name}
                  </span>
                  <span className="truncate text-[11px] text-[#8f9bff]/70">{tier.job}</span>
                </li>
              ))}
            </ul>
          </div>
        </div>

        <div className="flex flex-col gap-3 sm:hidden">
          <div className="grid grid-cols-2 gap-2">
            {SOCKETS.map((p, i) => (
              <button
                key={p.name}
                type="button"
                aria-pressed={socket === i}
                onClick={() => setSocket(i)}
                className={`rounded-xl border px-2.5 py-2 text-left ${socket === i ? "border-accent bg-accent-surface" : "border-line bg-surface"}`}
              >
                <span className="block text-[14px] font-semibold text-fg">{p.name}</span>
                <span className="block truncate text-[11px] text-fg-subtle">{p.note}</span>
              </button>
            ))}
          </div>
          <div className="rounded-xl bg-[#0d1024] px-3 py-2">
            <p className="text-[11px] text-[#8f9bff]/70">Tier Main picks for a job</p>
            <ul className="mt-1 flex flex-col gap-0.5">
              {TIERS.map((tier) => (
                <li key={tier.name} className="flex items-baseline justify-between gap-2">
                  <span className="font-mono text-[13px] text-[#b9c2ff]">{tier.name}</span>
                  <span className="truncate text-[12px] text-[#8f9bff]/70">{tier.job}</span>
                </li>
              ))}
            </ul>
          </div>
        </div>
        <p className="mt-2 text-[13px] text-fg-subtle">
          <span className="hidden sm:inline">Click a socket to move the cable.</span>
          <span className="sm:hidden">Pick how you connect.</span>
        </p>
      </div>
    </Slide>
  );
}

function Cable({ d, reduced }: { d: string; reduced: boolean }) {
  const move = reduced ? { duration: 0 } : { type: "spring" as const, stiffness: 120, damping: 14 };
  return (
    <g filter="url(#cable-shadow)">
      <motion.path initial={false} animate={{ d }} transition={move} fill="none" stroke="var(--accent)" strokeWidth={8} strokeLinecap="round" />
      <motion.path
        initial={false}
        animate={{ d }}
        transition={move}
        fill="none"
        stroke="white"
        strokeOpacity={0.35}
        strokeWidth={2}
        strokeLinecap="round"
        transform="translate(0 -2)"
      />
    </g>
  );
}

function Jack({ lit, hover, style }: { lit: boolean; hover?: boolean; style?: CSSProperties }) {
  const size = 30;
  return (
    <span
      className={`${style ? "absolute -translate-x-1/2 -translate-y-1/2" : "relative"} flex items-center justify-center rounded-full border transition-colors ${
        hover ? "group-hover:border-fg-subtle" : ""
      }`}
      style={{
        ...style,
        width: size,
        height: size,
        borderColor: lit ? "var(--accent)" : "var(--line-strong)",
        background: "radial-gradient(circle at 35% 30%, var(--surface-raised), var(--fill-strong))",
        boxShadow: "inset 0 1px 1px rgb(255 255 255 / 0.3), 0 2px 4px rgb(0 0 0 / 0.25)",
      }}
    >
      <span className="rounded-full bg-[#07080c]" style={{ width: size * 0.42, height: size * 0.42 }} />
    </span>
  );
}
