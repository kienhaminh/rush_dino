import { Button as ButtonPrimitive } from "@base-ui/react/button";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";

// DESIGN.md §5 buttons: md radius, 28pt default face, flat (no shadows),
// 120ms hover. Secondary is the outlined hairline; ghost reads muted.
const buttonVariants = cva(
  "group/button inline-flex shrink-0 items-center justify-center rounded-lg border border-transparent bg-clip-padding text-[12.5px] [line-height:normal] font-medium whitespace-nowrap transition-colors duration-120 outline-none select-none focus-visible:ring-[1.5px] focus-visible:ring-ring/65 disabled:pointer-events-none disabled:opacity-45 aria-invalid:border-destructive aria-invalid:ring-[1.5px] aria-invalid:ring-destructive/40 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4",
  {
    variants: {
      variant: {
        default: "bg-primary text-primary-foreground hover:bg-primary-hover",
        outline:
          "border-input bg-transparent text-foreground hover:bg-muted active:bg-sidebar-accent aria-expanded:bg-muted",
        secondary:
          "bg-secondary text-secondary-foreground hover:bg-[color-mix(in_oklch,var(--secondary),var(--foreground)_5%)] aria-expanded:bg-secondary aria-expanded:text-secondary-foreground",
        // Filled without a hairline: settings-row actions.
        soft: "bg-muted text-foreground hover:bg-sidebar-accent dark:bg-sidebar-accent dark:hover:bg-[rgba(255,255,255,0.11)]",
        // The row's one emphasised action.
        tint: "bg-sidebar-accent font-semibold text-foreground hover:bg-[color-mix(in_srgb,var(--sidebar-accent),var(--foreground)_6%)]",
        ghost:
          "text-muted-foreground hover:bg-muted hover:text-foreground aria-expanded:bg-muted aria-expanded:text-foreground",
        destructive:
          "bg-transparent text-destructive hover:bg-[var(--danger-surface)] focus-visible:ring-destructive/40",
        link: "text-primary underline-offset-4 hover:underline",
      },
      size: {
        default:
          "h-[28px] gap-1.5 px-[11px] has-data-[icon=inline-end]:pr-2 has-data-[icon=inline-start]:pl-2",
        xs: "h-[20px] gap-1 rounded-md px-2 text-[11px] has-data-[icon=inline-end]:pr-1.5 has-data-[icon=inline-start]:pl-1.5 [&_svg:not([class*='size-'])]:size-3",
        sm: "h-[24px] gap-1 rounded-md px-2.5 text-xs has-data-[icon=inline-end]:pr-1.5 has-data-[icon=inline-start]:pl-1.5 [&_svg:not([class*='size-'])]:size-3.5",
        lg: "h-[32px] gap-1.5 px-3.5 text-[13.5px] has-data-[icon=inline-end]:pr-2.5 has-data-[icon=inline-start]:pl-2.5",
        row: "h-auto min-h-8 w-full justify-start gap-2 rounded-md px-2.5 py-1.5 text-left whitespace-normal",
        inline:
          "h-auto w-auto justify-start rounded-none px-0 py-0 text-left font-normal whitespace-normal",
        icon: "size-[28px]",
        "icon-xs":
          "size-[20px] rounded-md [&_svg:not([class*='size-'])]:size-3",
        "icon-sm": "size-[24px] rounded-md",
        "icon-lg": "size-[32px]",
      },
    },
    compoundVariants: [
      // Icon buttons are ghosts with an icon-colour glyph.
      {
        variant: "ghost",
        size: ["icon", "icon-xs", "icon-sm", "icon-lg"],
        className: "text-[var(--icon)]",
      },
    ],
    defaultVariants: {
      variant: "default",
      size: "default",
    },
  },
);

function Button({
  className,
  variant = "default",
  size = "default",
  ...props
}: ButtonPrimitive.Props & VariantProps<typeof buttonVariants>) {
  return (
    <ButtonPrimitive
      data-slot="button"
      className={cn(buttonVariants({ variant, size, className }))}
      {...props}
    />
  );
}

export { Button, buttonVariants };
