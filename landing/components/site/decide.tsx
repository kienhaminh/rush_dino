"use client";

export type Decision = "approved" | "denied";

export function Decide({ onDecide }: { onDecide: (d: Decision) => void }) {
  return (
    <span className="flex shrink-0 items-center gap-1">
      <button
        type="button"
        onClick={() => onDecide("denied")}
        className="h-7 rounded-lg px-2.5 text-[12.5px] font-medium text-fg transition-colors hover:bg-fill"
      >
        Not now
      </button>
      <button
        type="button"
        onClick={() => onDecide("approved")}
        className="h-7 rounded-lg bg-accent px-3 text-[12.5px] font-semibold text-on-accent transition-colors hover:bg-accent-hover"
      >
        Go ahead
      </button>
    </span>
  );
}
