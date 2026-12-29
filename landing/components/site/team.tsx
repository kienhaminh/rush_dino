/* The sample team shown across the page. Portraits in public/bots/ are rendered by the desktop app's own
   avatar renderer (crates/desktop/dino), one file per presence: rest, thinking, reading, writing, focused, done. */

export type BotId = "dino" | "anky" | "cera" | "para" | "steg";
export type Presence = "rest" | "thinking" | "reading" | "writing" | "focused" | "done";
/** Where a bot's model comes from: a subscription sign-in (ChatGPT, Claude) or a coding CLI signed in on the server. */
export type Harness = "chatgpt" | "claudeai" | "claude" | "codex" | "opencode" | "antigravity";

export const HARNESS: Record<Harness, { name: string; logo: string; invert?: boolean }> = {
  chatgpt: { name: "ChatGPT", logo: "/logos/openai.svg", invert: true },
  claudeai: { name: "Claude", logo: "/logos/claude-color.svg" },
  claude: { name: "Claude Code", logo: "/logos/claude-color.svg" },
  codex: { name: "Codex", logo: "/logos/openai.svg", invert: true },
  opencode: { name: "OpenCode", logo: "/logos/opencode.svg", invert: true },
  antigravity: { name: "Antigravity", logo: "/logos/antigravity-color.svg" },
};

export const BOTS: Record<BotId, { name: string; about: string }> = {
  dino: { name: "Dino", about: "Leads" },
  anky: { name: "Anky", about: "Writes" },
  cera: { name: "Cera", about: "Checks" },
  para: { name: "Para", about: "Researches" },
  steg: { name: "Steg", about: "Telegram" },
};

type AvatarProps = {
  bot: BotId;
  presence?: Presence;
  size?: number;
  className?: string;
};

/** A bot's portrait. */
export function BotAvatar({ bot, presence = "rest", size = 34, className }: AvatarProps) {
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
