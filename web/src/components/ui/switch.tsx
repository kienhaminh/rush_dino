"use client";

import { Switch as SwitchPrimitive } from "@base-ui/react/switch";
import { cn } from "cn";

// Design System Switch (docs/design.md §5.2): a pill track, borderStrong
// when off and accent when on, with an onAccent thumb that throws in 150 ms.
// Focus is the 2px signal outline.
function Switch({ className, ...props }: SwitchPrimitive.Root.Props) {
  return (
    <SwitchPrimitive.Root
      data-slot="switch"
      className={cn(
        "peer relative inline-flex h-4 w-7 shrink-0 cursor-pointer items-center rounded-full bg-input p-0.5 transition-colors duration-(--motion-press) ease-out outline-none after:absolute after:-inset-x-2 after:-inset-y-2 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-signal disabled:cursor-not-allowed disabled:opacity-45 data-checked:bg-signal aria-invalid:ring-2 aria-invalid:ring-destructive/40",
        className,
      )}
      {...props}
    >
      <SwitchPrimitive.Thumb
        data-slot="switch-thumb"
        className="pointer-events-none block size-3 rounded-full bg-signal-foreground transition-transform duration-(--motion-press) ease-out data-checked:translate-x-3"
      />
    </SwitchPrimitive.Root>
  );
}

export { Switch };
