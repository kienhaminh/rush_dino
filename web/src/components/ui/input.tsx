import * as React from "react";
import { Input as InputPrimitive } from "@base-ui/react/input";
import { cn } from "cn";

function Input({
  className,
  type,
  density = "default",
  align = "start",
  ...props
}: React.ComponentProps<"input"> & {
  density?: "default" | "compact";
  align?: "start" | "end";
}) {
  return (
    <InputPrimitive
      type={type}
      data-slot="input"
      data-density={density}
      data-align={align}
      className={cn(
        "h-7 w-full min-w-0 rounded-lg border-0 bg-muted px-2.5 py-1 text-sm text-foreground shadow-control transition-shadow outline-none file:inline-flex file:h-6 file:border-0 file:bg-transparent file:text-sm file:font-medium file:text-foreground placeholder:text-subtle-foreground focus-visible:inset-ring focus-visible:inset-ring-signal focus-visible:ring-3 focus-visible:ring-signal/25 disabled:pointer-events-none disabled:cursor-not-allowed disabled:opacity-50 aria-invalid:inset-ring aria-invalid:inset-ring-destructive aria-invalid:ring-3 aria-invalid:ring-destructive/18 data-[density=compact]:h-6 data-[density=compact]:rounded-md data-[density=compact]:px-2 data-[density=compact]:py-0 data-[density=compact]:text-xs max-[640px]:data-[density=compact]:min-h-[32px] data-[align=end]:text-right",
        className,
      )}
      {...props}
    />
  );
}

export { Input };
