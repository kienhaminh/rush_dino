import * as React from "react";
import { cn } from "cn";

function Textarea({
  className,
  variant = "default",
  ...props
}: React.ComponentProps<"textarea"> & { variant?: "default" | "code" }) {
  return (
    <textarea
      data-slot="textarea"
      data-variant={variant}
      className={cn(
        "flex field-sizing-content min-h-18 w-full rounded-lg border-0 bg-muted px-2.5 py-2 text-sm text-foreground shadow-control transition-shadow outline-none placeholder:text-subtle-foreground focus-visible:inset-ring focus-visible:inset-ring-signal focus-visible:ring-3 focus-visible:ring-signal/25 disabled:cursor-not-allowed disabled:opacity-50 aria-invalid:inset-ring aria-invalid:inset-ring-destructive aria-invalid:ring-3 aria-invalid:ring-destructive/18 data-[variant=code]:font-mono data-[variant=code]:text-xs",
        className,
      )}
      {...props}
    />
  );
}

export { Textarea };
