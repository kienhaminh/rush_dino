import { Radio as RadioPrimitive } from "@base-ui/react/radio";
import { RadioGroup as RadioGroupPrimitive } from "@base-ui/react/radio-group";
import { cn } from "cn";

function RadioGroup({ className, ...props }: RadioGroupPrimitive.Props) {
  return (
    <RadioGroupPrimitive
      data-slot="radio-group"
      className={cn("grid w-full gap-2", className)}
      {...props}
    />
  );
}

function RadioGroupItem({ className, ...props }: RadioPrimitive.Root.Props) {
  return (
    <RadioPrimitive.Root
      data-slot="radio-group-item"
      className={cn(
        "group/radio-group-item peer relative flex aspect-square size-4 shrink-0 rounded-full bg-transparent ring ring-input ring-inset transition-[background-color,box-shadow] outline-none after:absolute after:-inset-x-3 after:-inset-y-2 not-disabled:hover:ring-icon focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-signal group-has-[:focus-visible]/field-label:outline-none disabled:cursor-not-allowed disabled:opacity-50 aria-invalid:ring-destructive data-checked:bg-signal data-checked:ring-0 aria-invalid:data-checked:bg-destructive aria-invalid:data-checked:ring-0",
        className,
      )}
      {...props}
    >
      <RadioPrimitive.Indicator
        data-slot="radio-group-indicator"
        className="flex size-4 items-center justify-center"
      >
        <span className="absolute top-1/2 left-1/2 size-1.5 -translate-x-1/2 -translate-y-1/2 rounded-full bg-signal-foreground" />
      </RadioPrimitive.Indicator>
    </RadioPrimitive.Root>
  );
}

export { RadioGroup, RadioGroupItem };
