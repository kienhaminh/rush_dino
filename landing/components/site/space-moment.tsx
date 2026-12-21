"use client";

import { useEffect, useState, type ReactNode } from "react";
import { Icon, type IconName } from "./icons";
import { BotAvatar, type BotId } from "./team";

type SpaceFile = {
  id: string;
  name: string;
  kind: string;
  icon: IconName;
  bot: BotId;
  userPrompt: string;
  botReply: string;
  preview: ReactNode;
};

const SPACE_FILES: SpaceFile[] = [
  {
    id: "doc",
    name: "Launch plan.md",
    kind: "Document",
    icon: "file-text",
    bot: "dino",
    userPrompt: "Turn the release notes into a Friday checklist.",
    botReply: "Added 3 launch checks and kept the draft.",
    preview: (
      <div className="flex h-[112px] flex-col justify-center space-y-1.5 rounded-[10px] border border-hair bg-sunken p-3 text-[12px]">
        <div className="flex items-center justify-between text-[11px] font-semibold text-fg-muted">
          <span>Friday Launch</span>
          <span className="text-success">2 / 3 ready</span>
        </div>
        <div className="flex items-center gap-2 text-fg">
          <span className="flex size-3.5 items-center justify-center rounded-[4px] bg-success-surface text-success">
            <Icon name="check" size={10} strokeWidth={2.5} />
          </span>
          <span>Publish macOS .dmg build</span>
        </div>
        <div className="flex items-center gap-2 text-fg">
          <span className="flex size-3.5 items-center justify-center rounded-[4px] bg-success-surface text-success">
            <Icon name="check" size={10} strokeWidth={2.5} />
          </span>
          <span>Verify docs.rushdino.app</span>
        </div>
        <div className="flex items-center gap-2 text-fg-muted">
          <span className="size-3.5 rounded-[4px] border border-border-strong" />
          <span>Post release changelog</span>
        </div>
      </div>
    ),
  },
  {
    id: "canvas",
    name: "Landing.canvas",
    kind: "Canvas",
    icon: "frame",
    bot: "anky",
    userPrompt: "Make the headline about Friday's launch.",
    botReply: "Done, the hero frame is updated.",
    preview: (
      <div className="flex h-[112px] flex-col justify-center rounded-[10px] bg-[linear-gradient(135deg,#4F46E5,#7B61FF_55%,#6584FF)] px-4 text-white">
        <span className="flex items-center justify-between text-[10px] font-semibold tracking-[0.08em] text-white/75 uppercase">
          <span>Hero frame</span>
          <span className="font-mono">1200×630</span>
        </span>
        <span className="mt-1 text-[16px] leading-tight font-semibold">Launching Friday.</span>
        <span className="mt-1 text-[11.5px] text-white/80">Your AI bots, one workspace.</span>
      </div>
    ),
  },
  {
    id: "music",
    name: "Jingle.song",
    kind: "Music Studio",
    icon: "music",
    bot: "para",
    userPrompt: "Lift the chorus synth and tighten the kick.",
    botReply: "Raised Lead +2 dB and quantized bars 5–8.",
    preview: (
      <div className="flex h-[112px] flex-col justify-center space-y-2 rounded-[10px] border border-hair bg-sunken p-3 text-[11.5px]">
        <div className="flex items-center justify-between text-fg-muted">
          <span className="flex items-center gap-2">
            <span className="font-semibold text-fg">Chorus</span>
            <span className="text-fg-subtle">118 BPM</span>
          </span>
          <span className="font-mono text-[10.5px]">0:14 / 0:30</span>
        </div>
        <div className="space-y-1.5">
          <div className="flex items-center gap-2">
            <span className="w-10 text-[10.5px] text-fg-subtle">Lead</span>
            <div className="grid flex-1 grid-cols-6 gap-1">
              <span className="h-3 rounded-[3px] bg-accent/80" />
              <span className="h-3 rounded-[3px] bg-accent/55" />
              <span className="col-span-2 h-3 rounded-[3px] bg-accent" />
              <span className="h-3 rounded-[3px] bg-accent/70" />
              <span className="h-3 rounded-[3px] bg-accent/90" />
            </div>
          </div>
          <div className="flex items-center gap-2">
            <span className="w-10 text-[10.5px] text-fg-subtle">Drums</span>
            <div className="grid flex-1 grid-cols-8 gap-1">
              <span className="h-2.5 rounded-[2px] bg-[#AC7BE8]" />
              <span className="h-2.5 rounded-[2px] bg-fill" />
              <span className="h-2.5 rounded-[2px] bg-[#AC7BE8]" />
              <span className="h-2.5 rounded-[2px] bg-fill" />
              <span className="h-2.5 rounded-[2px] bg-[#AC7BE8]" />
              <span className="h-2.5 rounded-[2px] bg-fill" />
              <span className="h-2.5 rounded-[2px] bg-[#AC7BE8]" />
              <span className="h-2.5 rounded-[2px] bg-[#AC7BE8]/70" />
            </div>
          </div>
        </div>
      </div>
    ),
  },
  {
    id: "video",
    name: "Teaser.rdvideo",
    kind: "Video Project",
    icon: "clapperboard",
    bot: "steg",
    userPrompt: "Trim the intro to 2s and speed up the demo cut.",
    botReply: "Trimmed Intro to 00:02 and synced Demo.",
    preview: (
      <div className="flex h-[112px] flex-col justify-center space-y-2 rounded-[10px] border border-hair bg-sunken p-3 text-[11.5px]">
        <div className="flex items-center justify-between text-fg-muted">
          <span className="flex items-center gap-2">
            <span className="font-semibold text-fg">Timeline</span>
            <span className="text-fg-subtle">16:9</span>
          </span>
          <span className="font-mono text-[10.5px]">00:08:12</span>
        </div>
        <div className="flex gap-1.5">
          <div className="w-[22%] rounded-[5px] bg-accent-surface px-2 py-1.5 text-[10.5px] font-medium text-accent-text">
            Intro 2s
          </div>
          <div className="flex-1 rounded-[5px] bg-item px-2 py-1.5 text-[10.5px] font-medium text-fg">
            Space Demo
          </div>
          <div className="w-[24%] rounded-[5px] bg-attention-surface px-2 py-1.5 text-[10.5px] font-medium text-attention">
            CTA
          </div>
        </div>
        <div className="h-1.5 w-full overflow-hidden rounded-full bg-fill">
          <div className="h-full w-2/3 rounded-full bg-accent" />
        </div>
      </div>
    ),
  },
];

/** Interactive Space mockup showing live switching across Document, Canvas, Music, and Video files. */
export function SpaceMoment() {
  const [activeIndex, setActiveIndex] = useState(1);
  const [paused, setPaused] = useState(false);

  useEffect(() => {
    if (paused) return;
    if (typeof window !== "undefined" && window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
      return;
    }
    const timer = window.setInterval(() => {
      setActiveIndex((prev) => (prev + 1) % SPACE_FILES.length);
    }, 4500);
    return () => window.clearInterval(timer);
  }, [paused]);

  const active = SPACE_FILES[activeIndex];

  return (
    <div
      className="w-full max-w-[540px] overflow-hidden rounded-[18px] bg-raised text-[13px] shadow-float"
      onMouseEnter={() => setPaused(true)}
      onMouseLeave={() => setPaused(false)}
      onFocusCapture={() => setPaused(true)}
      onBlurCapture={() => setPaused(false)}
    >
      <div className="flex items-center justify-between border-b border-hair px-4 py-2.5 text-[12.5px]">
        <div className="flex items-center gap-2">
          <Icon name="folder" size={14} className="text-icon" />
          <span className="font-semibold">Launch</span>
          <span className="text-fg-subtle">Space</span>
        </div>
        <span className="rounded-[5px] bg-accent-surface px-1.5 py-0.5 text-[11px] font-medium text-accent-text">
          {active.kind}
        </span>
      </div>

      <div className="grid sm:grid-cols-[176px_1fr]">
        <div className="border-hair p-3 sm:border-r">
          <p className="px-1.5 pb-1.5 text-[11.5px] font-semibold text-fg-subtle">Files</p>
          <div role="tablist" aria-label="Space file types" aria-orientation="vertical" className="space-y-0.5">
            {SPACE_FILES.map((file, idx) => {
              const selected = idx === activeIndex;
              return (
                <button
                  key={file.id}
                  id={`space-tab-${file.id}`}
                  role="tab"
                  type="button"
                  aria-selected={selected}
                  aria-controls={`space-panel-${file.id}`}
                  tabIndex={selected ? 0 : -1}
                  onClick={() => {
                    setActiveIndex(idx);
                    setPaused(true);
                  }}
                  onKeyDown={(e) => {
                    if (e.key === "ArrowDown") {
                      e.preventDefault();
                      const next = (idx + 1) % SPACE_FILES.length;
                      setActiveIndex(next);
                      setPaused(true);
                      document.getElementById(`space-tab-${SPACE_FILES[next].id}`)?.focus();
                    } else if (e.key === "ArrowUp") {
                      e.preventDefault();
                      const prev = (idx - 1 + SPACE_FILES.length) % SPACE_FILES.length;
                      setActiveIndex(prev);
                      setPaused(true);
                      document.getElementById(`space-tab-${SPACE_FILES[prev].id}`)?.focus();
                    }
                  }}
                  className={`flex w-full cursor-pointer items-center gap-2 rounded-[8px] px-2 py-1.5 text-left transition-colors ${
                    selected
                      ? "bg-accent-surface font-medium text-accent-text"
                      : "text-fg-muted hover:bg-tonal hover:text-fg"
                  }`}
                >
                  <Icon name={file.icon} size={14} className={selected ? "" : "text-icon"} />
                  <span className="truncate">{file.name}</span>
                </button>
              );
            })}
          </div>
        </div>

        <div
          key={active.id}
          id={`space-panel-${active.id}`}
          role="tabpanel"
          aria-labelledby={`space-tab-${active.id}`}
          className="space-stage-enter flex min-h-[320px] flex-col gap-3 border-t border-hair p-3.5 sm:h-[320px] sm:border-t-0"
        >
          <div>
            <p className="mb-1.5 flex items-center justify-between text-[11px] text-fg-subtle">
              <span className="font-semibold tracking-[0.04em] uppercase">Preview</span>
              <span className="font-mono">{active.name}</span>
            </p>
            {active.preview}
          </div>

          <div className="space-y-2 border-t border-hair pt-2.5">
            <p className="flex items-center gap-1.5 text-[11.5px] font-semibold text-fg-subtle">
              <Icon name="messages-square" size={13} />
              Chat about {active.name}
            </p>
            <p className="ml-auto w-fit max-w-[92%] rounded-[12px] rounded-br-[4px] bg-user-bubble px-2.5 py-1.5 leading-snug text-on-user-bubble">
              {active.userPrompt}
            </p>
            <div className="flex items-end gap-2">
              <BotAvatar bot={active.bot} size={22} />
              <p className="rounded-[12px] rounded-bl-[4px] bg-item px-2.5 py-1.5 leading-snug text-fg">
                {active.botReply}
              </p>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
