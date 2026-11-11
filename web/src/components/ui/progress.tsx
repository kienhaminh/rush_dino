import { Progress as ProgressPrimitive } from "@base-ui/react/progress";
import { cn } from "cn";

// Design System Feedback progress: a 4 px pill track on fill, the signal blue
// fill by default; attention and destructive tones keep their own fills.

type ProgressTone = "default" | "attention" | "destructive";

function Progress({
  className,
  children,
  value,
  min = 0,
  max = 100,
  tone = "default",
  ...props
}: ProgressPrimitive.Root.Props & { tone?: ProgressTone }) {
  const rawPercentage =
    value == null || !Number.isFinite(value)
      ? 0
      : ((value - min) * 100) / (max - min);
  const percentage = Number.isNaN(rawPercentage)
    ? 0
    : Math.min(100, Math.max(0, rawPercentage));

  return (
    <ProgressPrimitive.Root
      value={value}
      min={min}
      max={max}
      data-slot="progress"
      className={cn("flex flex-wrap gap-2.5 text-sm", className)}
      {...props}
    >
      {children}
      <ProgressTrack>
        <ProgressIndicator tone={tone} percentage={percentage} />
      </ProgressTrack>
    </ProgressPrimitive.Root>
  );
}

function ProgressTrack({ className, ...props }: ProgressPrimitive.Track.Props) {
  return (
    <ProgressPrimitive.Track
      className={cn(
        "relative flex h-1 w-full items-center overflow-x-hidden rounded-full bg-muted",
        className,
      )}
      data-slot="progress-track"
      {...props}
    />
  );
}

function ProgressIndicator({
  className,
  tone = "default",
  percentage,
  style,
  ...props
}: ProgressPrimitive.Indicator.Props & {
  tone?: ProgressTone;
  percentage?: number;
}) {
  return (
    <ProgressPrimitive.Indicator
      data-slot="progress-indicator"
      className={cn(
        "h-full rounded-full",
        percentage !== undefined &&
          "w-full origin-left transition-transform duration-200 ease-out motion-reduce:transition-none",
        tone === "default" && "bg-signal",
        tone === "attention" && "bg-attention-fill",
        tone === "destructive" && "bg-destructive",
        className,
      )}
      style={
        percentage === undefined
          ? style
          : {
              ...style,
              width: "100%",
              transform: `scaleX(${percentage / 100})`,
            }
      }
      {...props}
    />
  );
}

function ProgressLabel({ className, ...props }: ProgressPrimitive.Label.Props) {
  return (
    <ProgressPrimitive.Label
      className={cn("text-sm font-medium text-foreground", className)}
      data-slot="progress-label"
      {...props}
    />
  );
}

function ProgressValue({ className, ...props }: ProgressPrimitive.Value.Props) {
  return (
    <ProgressPrimitive.Value
      className={cn(
        "ml-auto text-sm text-muted-foreground tabular-nums",
        className,
      )}
      data-slot="progress-value"
      {...props}
    />
  );
}

export {
  Progress,
  ProgressTrack,
  ProgressIndicator,
  ProgressLabel,
  ProgressValue,
};
