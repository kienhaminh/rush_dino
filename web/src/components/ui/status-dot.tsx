import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";

// Design System status dot (docs/design.md §5.2 Status): accent running,
// attentionFill waiting, successFill done, danger failed, icon idle. Colour
// never stands alone: put a label beside the dot, or pass `label` for
// screen readers when the row already says it visually.
const statusDotVariants = cva("inline-block shrink-0 rounded-full", {
  variants: {
    status: {
      running: "bg-signal",
      waiting: "bg-attention-fill",
      done: "bg-success-fill",
      failed: "bg-destructive",
      idle: "bg-icon",
    },
    size: {
      default: "size-2",
      sm: "size-1.5",
    },
  },
  defaultVariants: { status: "idle", size: "default" },
});

type StatusDotStatus = NonNullable<
  VariantProps<typeof statusDotVariants>["status"]
>;

function StatusDot({
  className,
  status,
  size,
  label,
  ...props
}: React.ComponentProps<"span"> &
  VariantProps<typeof statusDotVariants> & { label?: string }) {
  return (
    <span
      data-slot="status-dot"
      data-status={status ?? "idle"}
      role={label ? "img" : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
      className={cn(statusDotVariants({ status, size }), className)}
      {...props}
    />
  );
}

export { StatusDot, type StatusDotStatus };
