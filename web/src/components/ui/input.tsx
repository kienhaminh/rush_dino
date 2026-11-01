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
        "h-[30px] w-full min-w-0 rounded-lg border border-input bg-card px-2.5 py-1 text-base transition-colors outline-none file:inline-flex file:h-6 file:border-0 file:bg-transparent file:text-sm file:font-medium file:text-foreground placeholder:text-muted-foreground focus-visible:border-ring focus-visible:ring-[1.5px] focus-visible:ring-ring/65 disabled:pointer-events-none disabled:cursor-not-allowed disabled:bg-input/50 disabled:opacity-50 aria-invalid:border-destructive aria-invalid:ring-[1.5px] aria-invalid:ring-destructive/20 md:text-sm dark:bg-input/30 dark:disabled:bg-input/80 dark:aria-invalid:border-destructive/50 dark:aria-invalid:ring-destructive/40 data-[density=compact]:h-6 data-[density=compact]:px-2 data-[density=compact]:py-0 data-[density=compact]:text-xs max-[640px]:data-[density=compact]:min-h-[32px] data-[align=end]:text-right",
        className,
      )}
      {...props}
    />
  );
}

export { Input };
