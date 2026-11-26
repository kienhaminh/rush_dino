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
        "flex field-sizing-content min-h-18 w-full rounded-lg border border-hair-strong bg-background px-2.5 py-2 text-sm text-foreground transition-[border-color,box-shadow] outline-none hover:border-input placeholder:text-subtle-foreground focus-visible:border-signal focus-visible:ring-3 focus-visible:ring-signal/25 disabled:cursor-not-allowed disabled:opacity-50 aria-invalid:border-destructive aria-invalid:ring-3 aria-invalid:ring-destructive/18 data-[variant=code]:font-mono data-[variant=code]:text-xs",
        className,
      )}
      {...props}
    />
  );
}

export { Textarea };
