"use client";

import { motion } from "motion/react";
import Image from "next/image";
import { useState, type CSSProperties } from "react";
import { Soon } from "./soon";
import { Slide, SlideHeader } from "./slide";
import { useReducedMotion } from "./use-media";

const VW = 880;
const VH = 300;
const HOME = { x: 120, y: 168 };

const PROVIDERS = [
  { name: "OpenAI", note: "cloud", models: ["GPT-6 Sol", "GPT-5.4 mini"], x: 340 },
  { name: "Anthropic", note: "cloud", models: ["Claude Opus 5.5", "Claude Sonnet 5"], x: 480 },
  { name: "Ollama", note: "on your computer", models: ["llama3.3", "qwen3"], x: 620 },
];
const PROVIDER_Y = 92;

const CODING = [
  { name: "Claude Code", ready: true, x: 340 },
  { name: "Codex", ready: false, x: 480 },
  { name: "Gemini CLI", ready: false, x: 580 },
  { name: "Cursor", ready: false, x: 700 },
];
const CODING_Y = 256;

const pct = (x: number, y: number) => ({ left: `${(x / VW) * 100}%`, top: `${(y / VH) * 100}%` });
const cable = (x: number, y: number, sag: number) =>
  `M ${HOME.x} ${HOME.y} C ${HOME.x + 60} ${HOME.y + sag}, ${x - 70} ${y + sag}, ${x} ${y}`;

export function Models() {
  const reduced = useReducedMotion();
  const [provider, setProvider] = useState(1);
  const [model, setModel] = useState(1);
  const current = PROVIDERS[provider];

  const plug = (i: number) => {
    setProvider(i);
    setModel(0);
  };

  return (
    <Slide id="models" label="Models">
      <SlideHeader title="Use the models you like.">
        OpenAI, Anthropic, or a model on your own computer with Ollama. Sign in with your ChatGPT or Claude account{" "}
        <Soon className="-translate-y-px" />. Coding work can go to Claude Code.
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
            <line x1={250} x2={VW - 30} y1={200} y2={200} stroke="var(--line-strong)" strokeDasharray="2 5" />
            <Cable d={cable(CODING[0].x - 11, CODING_Y, 40)} color="var(--success)" reduced={reduced} />
            <Cable d={cable(current.x, PROVIDER_Y + 15, 60)} color="var(--accent)" reduced={reduced} />
          </svg>

          <div className="absolute flex -translate-x-1/2 -translate-y-1/2 flex-col items-center" style={pct(HOME.x, 84)}>
            <Image src="/app-icon.png" alt="" width={52} height={52} className="size-[52px] rounded-2xl shadow-lift" />
            <span className="mt-1.5 text-[13px] font-semibold text-fg">RushDino</span>
          </div>
          <Jack style={pct(HOME.x, HOME.y)} lit />

          {PROVIDERS.map((p, i) => (
            <button
              key={p.name}
              type="button"
              aria-pressed={provider === i}
              aria-label={`Plug into ${p.name}`}
              onClick={() => plug(i)}
              className="group absolute flex -translate-x-1/2 flex-col items-center"
              style={{ ...pct(p.x, PROVIDER_Y - 58) }}
            >
              <span className="flex items-center gap-1.5 text-[14px] font-semibold text-fg">
                <span
                  className={`size-2 rounded-full transition-[background-color,box-shadow] duration-300 ${
                    provider === i ? "bg-accent shadow-[0_0_10px_2px_var(--glow)]" : "bg-fill-strong"
                  }`}
                />
                {p.name}
              </span>
              <span className="text-[12px] text-fg-subtle">{p.note}</span>
              <span className="mt-2">
                <Jack lit={provider === i} hover />
              </span>
            </button>
          ))}

          <div
            className="absolute w-[19%] -translate-y-1/2 rounded-xl border border-line-strong bg-[#0d1024] px-3 py-2.5 text-left shadow-[inset_0_2px_8px_rgb(0_0_0/0.5)]"
            style={pct(706, PROVIDER_Y)}
          >
            <p className="text-[11px] text-[#8f9bff]/70">Model</p>
            <p className="truncate font-mono text-[14px] font-semibold text-[#b9c2ff] [text-shadow:0_0_10px_rgb(146_158_254/0.6)]">
              {current.models[model]}
            </p>
            <div className="mt-1.5 flex gap-1">
              {current.models.map((m, i) => (
                <button
                  key={m}
                  type="button"
                  aria-pressed={model === i}
                  aria-label={`Use ${m}`}
                  onClick={() => setModel(i)}
                  className={`h-1.5 flex-1 rounded-full transition-colors ${model === i ? "bg-[#8f9bff]" : "bg-white/15 hover:bg-white/30"}`}
                />
              ))}
            </div>
          </div>

          <span className="absolute -translate-y-1/2 text-[12px] font-semibold text-fg-subtle" style={pct(329, 224)}>
            Coding agents
          </span>
          {CODING.map((c) => (
            <div key={c.name} className="absolute flex -translate-y-1/2 items-center gap-2" style={pct(c.x - 11, CODING_Y)}>
              <Jack lit={c.ready} color={c.ready ? "var(--success)" : undefined} small />
              <span className={`text-[13px] font-medium whitespace-nowrap ${c.ready ? "text-fg" : "text-fg-subtle"}`}>{c.name}</span>
            </div>
          ))}
          <span className="absolute -translate-y-1/2" style={pct(790, CODING_Y)}>
            <Soon />
          </span>
        </div>

        <div className="flex flex-col gap-3 sm:hidden">
          <div className="grid grid-cols-3 gap-2">
            {PROVIDERS.map((p, i) => (
              <button
                key={p.name}
                type="button"
                aria-pressed={provider === i}
                onClick={() => plug(i)}
                className={`rounded-xl border px-2.5 py-2 text-left ${provider === i ? "border-accent bg-accent-surface" : "border-line bg-surface"}`}
              >
                <span className="block text-[14px] font-semibold text-fg">{p.name}</span>
                <span className="block truncate text-[11px] text-fg-subtle">{p.note}</span>
              </button>
            ))}
          </div>
          <p className="rounded-xl bg-[#0d1024] px-3 py-2 font-mono text-[14px] text-[#b9c2ff]">{current.models[model]}</p>
          <ul className="flex flex-wrap gap-1.5">
            {CODING.map((c) => (
              <li key={c.name} className="flex items-center gap-1.5 rounded-full border border-line bg-surface px-2.5 py-1 text-[13px]">
                {c.ready && <span className="size-1.5 rounded-full bg-success" />}
                {c.name}
                {!c.ready && <Soon />}
              </li>
            ))}
          </ul>
        </div>
        <p className="mt-2 text-[13px] text-fg-subtle">Click a socket to move the cable. Sample models.</p>
      </div>
    </Slide>
  );
}

function Cable({ d, color, reduced }: { d: string; color: string; reduced: boolean }) {
  const move = reduced ? { duration: 0 } : { type: "spring" as const, stiffness: 120, damping: 14 };
  return (
    <g filter="url(#cable-shadow)">
      <motion.path initial={false} animate={{ d }} transition={move} fill="none" stroke={color} strokeWidth={8} strokeLinecap="round" />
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

function Jack({
  lit,
  hover,
  small,
  color = "var(--accent)",
  style,
}: {
  lit: boolean;
  hover?: boolean;
  small?: boolean;
  color?: string;
  style?: CSSProperties;
}) {
  const size = small ? 22 : 30;
  return (
    <span
      className={`${style ? "absolute -translate-x-1/2 -translate-y-1/2" : "relative"} flex items-center justify-center rounded-full border transition-colors ${
        hover ? "group-hover:border-fg-subtle" : ""
      }`}
      style={{
        ...style,
        width: size,
        height: size,
        borderColor: lit ? color : "var(--line-strong)",
        background: "radial-gradient(circle at 35% 30%, var(--surface-raised), var(--fill-strong))",
        boxShadow: "inset 0 1px 1px rgb(255 255 255 / 0.3), 0 2px 4px rgb(0 0 0 / 0.25)",
      }}
    >
      <span className="rounded-full bg-[#07080c]" style={{ width: size * 0.42, height: size * 0.42 }} />
    </span>
  );
}
