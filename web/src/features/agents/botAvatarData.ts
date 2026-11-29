export const BOT_AVATAR_SHAPES = [
  "circle",
  "pebble",
  "squircle",
  "capsule",
  "triangle",
  "hexagon",
  "cloud",
  "droplet",
] as const;

export type BotAvatarShape = (typeof BOT_AVATAR_SHAPES)[number];

export const BOT_AVATAR_EXPRESSIONS = [
  "neutral",
  "attentive",
  "surprised",
  "excited",
  "happy",
  "laughing",
  "angry",
  "sad",
  "scared",
  "suspicious",
  "confused",
  "curious",
  "proud",
  "shy",
  "unimpressed",
  "sleepy",
] as const;

export type BotAvatarExpression = (typeof BOT_AVATAR_EXPRESSIONS)[number];

/** The faces a bot can rest on when it stores no choice; the rest are picked. */
export const CALM_EXPRESSIONS = [
  "neutral",
  "attentive",
  "happy",
  "curious",
  "proud",
  "shy",
] as const satisfies readonly BotAvatarExpression[];

/** `top` → `hex` → `bottom` light the body from the top left above 20 px. */
export const BOT_AVATAR_COLORS = [
  {
    id: "ink",
    label: "Ink",
    hex: "#3a3e48",
    top: "#75787f",
    bottom: "#2a2d36",
    eye: "#f1ede4",
  },
  {
    id: "brown",
    label: "Brown",
    hex: "#a0714f",
    top: "#bc9c84",
    bottom: "#83583b",
    eye: "#fff7ea",
  },
  {
    id: "red",
    label: "Red",
    hex: "#e5604f",
    top: "#ed9084",
    bottom: "#c9493e",
    eye: "#17191d",
  },
  {
    id: "orange",
    label: "Orange",
    hex: "#f08a3c",
    top: "#f4ad76",
    bottom: "#d37027",
    eye: "#17191d",
  },
  {
    id: "amber",
    label: "Amber",
    hex: "#efb23a",
    top: "#f4c975",
    bottom: "#d19624",
    eye: "#17191d",
  },
  {
    id: "green",
    label: "Green",
    hex: "#5bbf7a",
    top: "#8cd2a2",
    bottom: "#45a162",
    eye: "#17191d",
  },
  {
    id: "turquoise",
    label: "Turquoise",
    hex: "#2fb3a6",
    top: "#6dcac1",
    bottom: "#229288",
    eye: "#17191d",
  },
  {
    id: "blue",
    label: "Blue",
    hex: "#4a9df0",
    top: "#80baf4",
    bottom: "#3481d3",
    eye: "#17191d",
  },
  {
    id: "purple",
    label: "Purple",
    hex: "#9a6cf0",
    top: "#b898f4",
    bottom: "#7e52d3",
    eye: "#17191d",
  },
  {
    id: "pink",
    label: "Pink",
    hex: "#e86a9a",
    top: "#ef97b8",
    bottom: "#cb5180",
    eye: "#17191d",
  },
  {
    id: "grey",
    label: "Grey",
    hex: "#8a94a3",
    top: "#adb4bf",
    bottom: "#717a89",
    eye: "#17191d",
  },
  {
    id: "cream",
    label: "Cream",
    hex: "#f1ede4",
    top: "#f5f2ec",
    bottom: "#d6cebd",
    eye: "#17191d",
  },
] as const;

export type BotAvatarColor = (typeof BOT_AVATAR_COLORS)[number]["id"];

export type BotAvatarSpec = {
  shape: BotAvatarShape | string;
  expression: BotAvatarExpression | string;
  color: BotAvatarColor | string;
};

export const SHAPE_LABELS: Record<BotAvatarShape, string> = {
  circle: "Circle",
  pebble: "Pebble",
  squircle: "Squircle",
  capsule: "Capsule",
  triangle: "Triangle",
  hexagon: "Hexagon",
  cloud: "Cloud",
  droplet: "Droplet",
};

export const EXPRESSION_LABELS: Record<BotAvatarExpression, string> = {
  neutral: "Neutral",
  attentive: "Attentive",
  surprised: "Surprised",
  excited: "Excited",
  happy: "Happy",
  laughing: "Laughing",
  angry: "Angry",
  sad: "Sad",
  scared: "Scared",
  suspicious: "Suspicious",
  confused: "Confused",
  curious: "Curious",
  proud: "Proud",
  shy: "Shy",
  unimpressed: "Unimpressed",
  sleepy: "Sleepy",
};

/** Each body's outline, and where its eyes sit: centre and scale of the 64 px face drawn around (32, 31). */
export const SHAPE_GEOMETRY: Record<
  BotAvatarShape,
  { d: string; cx: number; cy: number; scale: number }
> = {
  circle: { d: "M32 6A26 26 0 1 1 31.99 6Z", cx: 32, cy: 31, scale: 1.06 },
  pebble: {
    d: "M33 10C48 9 58 19 57.5 33C57 47 46 56 31 55.5C16 55 6.5 46 6.5 33.5C6.5 20 18 11 33 10Z",
    cx: 32,
    cy: 31,
    scale: 1.11,
  },
  squircle: {
    d: "M32 7C51.5 7 57 12.5 57 32C57 51.5 51.5 57 32 57C12.5 57 7 51.5 7 32C7 12.5 12.5 7 32 7Z",
    cx: 32,
    cy: 31,
    scale: 1.06,
  },
  capsule: {
    d: "M32 5C42.5 5 50 12.5 50 23V41C50 51.5 42.5 59 32 59C21.5 59 14 51.5 14 41V23C14 12.5 21.5 5 32 5Z",
    cx: 32,
    cy: 27,
    scale: 0.89,
  },
  triangle: {
    d: "M36.4 13.8L55.1 47.2Q59.5 55 50.5 55L13.5 55Q4.5 55 8.9 47.2L27.6 13.8Q32 6 36.4 13.8Z",
    cx: 32,
    cy: 39,
    scale: 0.94,
  },
  hexagon: {
    d: "M37.2 7.5L51.1 15.5Q56.2 18.5 56.2 24.5L56.2 40.5Q56.2 46.5 51.1 49.5L37.2 57.5Q32 60.5 26.8 57.5L12.9 49.5Q7.8 46.5 7.8 40.5L7.8 24.5Q7.8 18.5 12.9 15.5L26.8 7.5Q32 4.5 37.2 7.5Z",
    cx: 32,
    cy: 31.5,
    scale: 1.06,
  },
  cloud: {
    d: "M17 52C10 52 5 46.8 5 40.2C5 34 9.6 29 15.6 28.4C16.4 19.3 23.6 12 32.6 12C40.6 12 47.4 17.8 49 25.6C55 26.8 59 32 59 38.4C59 45.9 53.3 52 46 52Z",
    cx: 32,
    cy: 35,
    scale: 1.06,
  },
  droplet: {
    d: "M28.6 9.4C30.4 7.2 33.6 7.2 35.4 9.4C42 17.4 52 30 52 40.5C52 51.5 43.2 59 32 59C20.8 59 12 51.5 12 40.5C12 30 22 17.4 28.6 9.4Z",
    cx: 32,
    cy: 41,
    scale: 0.94,
  },
};

export function hashSeed(input: string): number {
  let h = 2166136261;
  for (let i = 0; i < input.length; i += 1) {
    h ^= input.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h >>> 0;
}

/** Main stores no choice; it always wears this face. */
export const MAIN_BOT_AVATAR = {
  shape: "circle",
  expression: "happy",
  color: "blue",
} as const satisfies BotAvatarSpec;

export function resolveBotAvatar(
  agentId: string,
  explicit?: BotAvatarSpec | null,
): {
  shape: BotAvatarShape;
  expression: BotAvatarExpression;
  color: (typeof BOT_AVATAR_COLORS)[number];
} {
  if (agentId === "main") explicit = MAIN_BOT_AVATAR;
  const seed = hashSeed(agentId || "bot");
  const shape = BOT_AVATAR_SHAPES.includes(explicit?.shape as BotAvatarShape)
    ? (explicit!.shape as BotAvatarShape)
    : BOT_AVATAR_SHAPES[seed % BOT_AVATAR_SHAPES.length]!;
  const expression = BOT_AVATAR_EXPRESSIONS.includes(
    explicit?.expression as BotAvatarExpression,
  )
    ? (explicit!.expression as BotAvatarExpression)
    : CALM_EXPRESSIONS[(seed >>> 4) % CALM_EXPRESSIONS.length]!;
  const colorEntry =
    BOT_AVATAR_COLORS.find((c) => c.id === explicit?.color) ??
    BOT_AVATAR_COLORS[(seed >>> 8) % BOT_AVATAR_COLORS.length]!;
  return { shape, expression, color: colorEntry };
}

export function randomBotAvatar(): {
  shape: BotAvatarShape;
  expression: BotAvatarExpression;
  color: BotAvatarColor;
} {
  const pick = <T>(arr: readonly T[]): T =>
    arr[Math.floor(Math.random() * arr.length)]!;
  return {
    shape: pick(BOT_AVATAR_SHAPES),
    expression: pick(BOT_AVATAR_EXPRESSIONS),
    color: pick(BOT_AVATAR_COLORS).id,
  };
}

export type BotVisualState =
  | "idle"
  | "thinking"
  | "reading"
  | "writing"
  | "running"
  | "orbit"
  | "notification"
  | "blocked"
  | "done"
  | "failed";

/** How long a result stays on the face once the screen first sees it. */
export const OUTCOME_SHOW_MS = 5000;
/** A result older than this when first seen is not replayed. */
const OUTCOME_FRESH_MS = 60_000;

/** Until when a result first seen at `seenAt` stays on the face; 0 for never. */
export function outcomeShownUntil(
  outcomeAt: string | null | undefined,
  seenAt: number,
): number {
  if (!outcomeAt) return 0;
  const at = Date.parse(outcomeAt);
  if (Number.isNaN(at) || seenAt - at > OUTCOME_FRESH_MS) return 0;
  return seenAt + OUTCOME_SHOW_MS;
}

export function deriveBotVisualState({
  mood = "idle",
  activity,
  pendingApprovalCount = 0,
  outcome,
}: {
  mood?: string;
  activity?: string | null;
  pendingApprovalCount?: number;
  /** A result still on show, if any. */
  outcome?: string | null;
}): BotVisualState {
  if (mood === "blocked") return "blocked";
  if (mood === "waiting_approval" || pendingApprovalCount > 0)
    return "notification";
  if (activity === "reading") return "reading";
  if (activity === "writing") return "writing";
  if (activity === "running") return "running";
  if (activity === "talking") return "orbit";
  if (activity === "thinking") return "thinking";
  if (mood === "collaborating") return "orbit";
  if (mood === "focused" || mood === "researching") return "thinking";
  if (outcome === "failed") return "failed";
  if (outcome === "success") return "done";
  return "idle";
}
