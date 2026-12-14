/* The sample team shown across the page. Portraits in public/bots/ are rendered by the desktop app's own
   avatar renderer (crates/desktop/dino), one file per presence: rest, thinking, reading, writing, focused, done. */

export type BotId = "dino" | "anky" | "cera" | "para" | "steg";
export type Presence = "rest" | "thinking" | "reading" | "writing" | "focused" | "done";
/** Where a bot's model comes from: a subscription sign-in (ChatGPT, Claude) or a coding CLI signed in on the server. */
export type Harness = "chatgpt" | "claudeai" | "claude" | "codex" | "opencode" | "antigravity";

export const HARNESS: Record<Harness, { name: string; logo: string; plan: string; invert?: boolean }> = {
  chatgpt: { name: "ChatGPT", logo: "/logos/openai.svg", plan: "ChatGPT sign-in", invert: true },
  claudeai: { name: "Claude", logo: "/logos/claude-color.svg", plan: "Claude sign-in" },
  claude: { name: "Claude Code", logo: "/logos/claude-color.svg", plan: "Your Claude plan" },
  codex: { name: "Codex", logo: "/logos/openai.svg", plan: "Your ChatGPT plan", invert: true },
  opencode: { name: "OpenCode", logo: "/logos/opencode.svg", plan: "Any model OpenCode reaches", invert: true },
  antigravity: { name: "Antigravity", logo: "/logos/antigravity-color.svg", plan: "Your Google sign-in" },
};

export const BOTS: Record<BotId, { name: string; about: string; harness: Harness; color: string }> = {
  dino: { name: "Dino", about: "Leads", harness: "chatgpt", color: "#6584FF" },
  anky: { name: "Anky", about: "Writes", harness: "claudeai", color: "#FF896E" },
  cera: { name: "Cera", about: "Checks", harness: "codex", color: "#5DC18C" },
  para: { name: "Para", about: "Researches", harness: "antigravity", color: "#AC7BE8" },
  steg: { name: "Steg", about: "Telegram", harness: "opencode", color: "#F9BB39" },
};

export const ROSTER: BotId[] = ["dino", "anky", "cera", "para", "steg"];

type AvatarProps = {
  bot: BotId;
  presence?: Presence;
  size?: number;
  waiting?: boolean;
  className?: string;
};

/** A bot's portrait. `waiting` adds the app's amber "waiting on you" badge. */
export function BotAvatar({ bot, presence = "rest", size = 34, waiting, className }: AvatarProps) {
  return (
    <span className={`relative inline-flex shrink-0 ${className ?? ""}`} style={{ width: size, height: size }}>
      {/* eslint-disable-next-line @next/next/no-img-element -- small static portraits; next/image adds nothing here */}
      <img
        src={`/bots/${bot}-${presence}.webp`}
        alt=""
        width={size}
        height={size}
        draggable={false}
        className="size-full select-none object-contain"
      />
      {waiting && (
        <span
          aria-hidden
          className="absolute -right-0.5 -bottom-0.5 rounded-full border-2 border-[var(--badge-ring,var(--chrome))] bg-attention"
          style={{ width: Math.max(10, size * 0.32), height: Math.max(10, size * 0.32) }}
        />
      )}
    </span>
  );
}

/** A service's own mark. Black marks turn light in dark appearance, as in the app. */
export function Logo({ src, size = 16, invert, className }: { src: string; size?: number; invert?: boolean; className?: string }) {
  return (
    // eslint-disable-next-line @next/next/no-img-element -- tiny SVG marks
    <img
      src={src}
      alt=""
      width={size}
      height={size}
      className={`shrink-0 select-none ${invert ? "dark:invert" : ""} ${className ?? ""}`}
      draggable={false}
    />
  );
}

export function HarnessLogo({ harness, size = 16, className }: { harness: Harness; size?: number; className?: string }) {
  const h = HARNESS[harness];
  return <Logo src={h.logo} size={size} invert={h.invert} className={className} />;
}
