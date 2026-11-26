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

export const BOT_AVATAR_COLORS = [
  { id: "ink", label: "Ink", hex: "#0a0a0c", eye: "#f8fafc" },
  { id: "brown", label: "Brown", hex: "#8b5e3c", eye: "#fffbeb" },
  { id: "red", label: "Red", hex: "#e8483f", eye: "#ffffff" },
  { id: "orange", label: "Orange", hex: "#f08a24", eye: "#1c1917" },
  { id: "amber", label: "Amber", hex: "#f0b429", eye: "#1c1917" },
  { id: "green", label: "Green", hex: "#3ecf8e", eye: "#052e16" },
  { id: "turquoise", label: "Turquoise", hex: "#2fbfa0", eye: "#042f2e" },
  { id: "blue", label: "Blue", hex: "#3b93f0", eye: "#ffffff" },
  { id: "purple", label: "Purple", hex: "#8b5cf6", eye: "#ffffff" },
  { id: "pink", label: "Pink", hex: "#e152b0", eye: "#ffffff" },
  { id: "grey", label: "Grey", hex: "#a3a3a3", eye: "#171717" },
  { id: "cream", label: "Cream", hex: "#f1efe9", eye: "#1c1917" },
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

export const SHAPE_PATHS: Record<BotAvatarShape, string> = {
  circle:
    "M32 6C46.36 6 58 17.64 58 32C58 46.36 46.36 58 32 58C17.64 58 6 46.36 6 32C6 17.64 17.64 6 32 6Z",
  pebble:
    "M34 8C49 8 58 17 57 34C56 49 45 57 30 56C14 55 7 44 8 29C9 15 19 8 34 8Z",
  squircle:
    "M32 7C49 7 57 15 57 32C57 49 49 57 32 57C15 57 7 49 7 32C7 15 15 7 32 7Z",
  capsule:
    "M20 12C12.27 12 6 18.27 6 26V38C6 45.73 12.27 52 20 52H44C51.73 52 58 45.73 58 38V26C58 18.27 51.73 12 44 12H20Z",
  triangle:
    "M26.8 11.2C29.1 7.2 34.9 7.2 37.2 11.2L55.6 43.2C57.9 47.2 55 52.2 50.4 52.2H13.6C9 52.2 6.1 47.2 8.4 43.2L26.8 11.2Z",
  hexagon:
    "M28.5 8.1C30.7 6.8 33.3 6.8 35.5 8.1L51.9 17.6C54.1 18.9 55.4 21.2 55.4 23.7V40.3C55.4 42.8 54.1 45.1 51.9 46.4L35.5 55.9C33.3 57.2 30.7 57.2 28.5 55.9L12.1 46.4C9.9 45.1 8.6 42.8 8.6 40.3V23.7C8.6 21.2 9.9 18.9 12.1 17.6L28.5 8.1Z",
  cloud:
    "M22 14C26.5 9.5 34.5 9.5 39 14C44.5 13 50.5 16.5 52 22C56.5 24 58.5 30 56.5 35C58 41 53.5 47 47.5 47.5C45 52.5 39 55 33.5 53.5C28 56 21 53.5 18 48C12 48.5 7 43 8 37C5 31.5 7.5 24.5 13 22.5C13.5 17 17.5 13.5 22 14Z",
  droplet:
    "M32 7C36.5 13.5 54 27.5 54 39.5C54 50.5 44.5 57.5 32 57.5C19.5 57.5 10 50.5 10 39.5C10 27.5 27.5 13.5 32 7Z",
};

function hashSeed(input: string): number {
  let h = 2166136261;
  for (let i = 0; i < input.length; i += 1) {
    h ^= input.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h >>> 0;
}

export function resolveBotAvatar(
  agentId: string,
  explicit?: BotAvatarSpec | null,
): {
  shape: BotAvatarShape;
  expression: BotAvatarExpression;
  color: (typeof BOT_AVATAR_COLORS)[number];
} {
  const seed = hashSeed(agentId || "bot");
  const shape = BOT_AVATAR_SHAPES.includes(explicit?.shape as BotAvatarShape)
    ? (explicit!.shape as BotAvatarShape)
    : BOT_AVATAR_SHAPES[seed % BOT_AVATAR_SHAPES.length]!;
  const expression = BOT_AVATAR_EXPRESSIONS.includes(
    explicit?.expression as BotAvatarExpression,
  )
    ? (explicit!.expression as BotAvatarExpression)
    : BOT_AVATAR_EXPRESSIONS[(seed >>> 4) % BOT_AVATAR_EXPRESSIONS.length]!;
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
  const pick = <T,>(arr: readonly T[]): T =>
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
  | "orbit"
  | "notification"
  | "blocked"
  | "done";

export function deriveBotVisualState({
  mood = "idle",
  pendingApprovalCount = 0,
  lastCompletedAt,
}: {
  mood?: string;
  pendingApprovalCount?: number;
  lastCompletedAt?: string | null;
}): BotVisualState {
  if (mood === "blocked") return "blocked";
  if (mood === "waiting_approval" || pendingApprovalCount > 0)
    return "notification";
  if (mood === "collaborating") return "orbit";
  if (mood === "focused" || mood === "researching") return "thinking";
  if (lastCompletedAt) {
    const completedMs = Date.parse(lastCompletedAt);
    if (
      !Number.isNaN(completedMs) &&
      Date.now() - completedMs <= 10 * 60 * 1000
    ) {
      return "done";
    }
  }
  return "idle";
}
