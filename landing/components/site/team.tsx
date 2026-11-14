/** The sample teammates used across the page: each is a dinosaur with one job, its own colour and monogram. A fresh install has Main alone; the operator creates the rest. */
export const TEAM = {
  ptera: { name: "Ptera", species: "Pterodactyl", role: "research", mark: "Pt", color: "var(--teal)", foot: "claw" },
  para: { name: "Para", species: "Parasaurolophus", role: "writing", mark: "Pa", color: "var(--rose)", foot: "round" },
  bronto: { name: "Bronto", species: "Brontosaurus", role: "planning", mark: "Br", color: "var(--sky)", foot: "broad" },
  anky: { name: "Anky", species: "Ankylosaurus", role: "code", mark: "An", color: "var(--accent)", foot: "broad" },
} as const;

export type TeamName = keyof typeof TEAM;
export type AgentStatus = "idle" | "running" | "waiting";

export const teamLabel = (name: TeamName) => `${TEAM[name].name}, ${TEAM[name].role}`;

export function Mark({ name, size = 22, className }: { name: TeamName; size?: number; className?: string }) {
  const { mark, color } = TEAM[name];
  return (
    <span
      aria-hidden
      className={`inline-flex shrink-0 items-center justify-center rounded-[28%] font-semibold text-canvas ${className ?? ""}`}
      style={{
        width: size,
        height: size,
        fontSize: size * 0.42,
        background: `linear-gradient(160deg, color-mix(in srgb, ${color} 80%, white), ${color})`,
        boxShadow: `inset 0 -1px 0 color-mix(in srgb, ${color} 60%, black), 0 2px 6px -2px color-mix(in srgb, ${color} 70%, transparent)`,
      }}
    >
      {mark}
    </span>
  );
}

export function AgentMark({ name, size = 22, status }: { name: TeamName; size?: number; status: AgentStatus }) {
  return (
    <span className="relative inline-flex shrink-0">
      <Mark name={name} size={size} />
      <Badge status={status} size={size} />
    </span>
  );
}

const RING_PAD = 4;

function Badge({ status, size }: { status: AgentStatus; size: number }) {
  if (status === "running") {
    const box = size + RING_PAD * 2;
    const ring = {
      x: 1,
      y: 1,
      width: box - 2,
      height: box - 2,
      rx: size * 0.28 + RING_PAD - 1,
      fill: "none",
      strokeWidth: 2,
    };
    return (
      <svg aria-hidden width={box} height={box} className="absolute -top-1 -left-1 overflow-visible">
        <rect {...ring} stroke="var(--accent)" strokeOpacity={0.18} />
        <rect {...ring} stroke="var(--accent)" strokeLinecap="round" pathLength={100} className="trace" />
      </svg>
    );
  }
  if (status === "waiting")
    return (
      <span className="live-dot absolute -top-1 -right-1 size-2.5 rounded-full bg-attention-fill text-attention-fill" />
    );
  return null;
}
