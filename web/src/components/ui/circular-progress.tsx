import type { ComponentPropsWithoutRef, ReactNode } from "react";
import { cn } from "cn";

type CircularProgressProps = Omit<
  ComponentPropsWithoutRef<"span">,
  | "aria-valuemax"
  | "aria-valuemin"
  | "aria-valuenow"
  | "children"
  | "role"
  | "value"
> & {
  value: number | null;
  children: ReactNode;
  "aria-label": string;
  tone?: "default" | "attention" | "danger";
};

function CircularProgress({
  className,
  children,
  value,
  tone,
  "aria-label": ariaLabel,
  ...props
}: CircularProgressProps) {
  const clampedValue =
    value !== null && Number.isFinite(value)
      ? Math.min(100, Math.max(0, value))
      : null;
  const percentage = clampedValue ?? 0;
  const circumference = 2 * Math.PI * 14;
  const progressTone =
    tone ??
    (clampedValue !== null && clampedValue <= 10 ? "attention" : "default");

  return (
    <span
      data-slot="circular-progress"
      data-tone={progressTone}
      className={cn(
        "relative inline-flex size-[32px] shrink-0 items-center justify-center",
        className,
      )}
      role="progressbar"
      aria-label={ariaLabel}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={clampedValue ?? undefined}
      {...props}
    >
      <svg
        aria-hidden="true"
        className="pointer-events-none absolute inset-0 size-[32px]"
        viewBox="0 0 32 32"
        fill="none"
      >
        <circle
          cx="16"
          cy="16"
          r="14"
          stroke={
            progressTone === "danger" && percentage === 0
              ? "var(--destructive)"
              : "var(--border)"
          }
          strokeWidth="2"
        />
        {percentage > 0 && (
          <circle
            cx="16"
            cy="16"
            r="14"
            stroke={
              progressTone === "danger"
                ? "var(--destructive)"
                : progressTone === "attention"
                  ? "var(--attention-fill)"
                  : "var(--signal)"
            }
            strokeWidth="2"
            strokeLinecap="round"
            strokeDasharray={`${(percentage / 100) * circumference} ${circumference}`}
            transform="rotate(-90 16 16)"
          />
        )}
      </svg>
      <span className="relative flex size-[16px] items-center justify-center [&>img]:size-[16px] [&>svg]:size-[16px]">
        {children}
      </span>
    </span>
  );
}

export { CircularProgress };
