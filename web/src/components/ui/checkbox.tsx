"use client";

import { Checkbox as CheckboxPrimitive } from "@base-ui/react/checkbox";
import { cn } from "cn";
import { CheckIcon } from "lucide-react";

function Checkbox({ className, ...props }: CheckboxPrimitive.Root.Props) {
  return (
    <CheckboxPrimitive.Root
      data-slot="checkbox"
      className={cn(
        "peer relative flex size-4 shrink-0 items-center justify-center rounded-sm bg-transparent text-signal-foreground ring ring-input ring-inset transition-[background-color,box-shadow] outline-none group-has-disabled/field:opacity-50 after:absolute after:-inset-x-3 after:-inset-y-2 not-disabled:hover:ring-icon focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-signal group-has-[:focus-visible]/field-label:outline-none disabled:cursor-not-allowed disabled:opacity-50 aria-invalid:ring-destructive data-checked:bg-signal data-checked:ring-0 aria-invalid:data-checked:bg-destructive aria-invalid:data-checked:ring-0",
        className,
      )}
      {...props}
    >
      <CheckboxPrimitive.Indicator
        data-slot="checkbox-indicator"
        className="grid place-content-center text-current transition-none [&>svg]:size-[12px]"
      >
        <CheckIcon />
      </CheckboxPrimitive.Indicator>
    </CheckboxPrimitive.Root>
  );
}

export { Checkbox };
