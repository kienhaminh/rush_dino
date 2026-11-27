import { Toggle as TogglePrimitive } from "@base-ui/react/toggle";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";

// Design System Toggle: a 6px button that stays pressed (5px at sm). Ghost (muted label,
// icon-colour glyph) when off, fill on hover, selection face and text label
// when pressed; outline adds a 1px border that drops when pressed. Focus is
// the 2px signal outline; blue never fills a toggle.
const toggleVariants = cva(
  "group/toggle inline-flex items-center justify-center gap-1.5 border border-transparent text-sm [line-height:normal] font-medium whitespace-nowrap text-muted-foreground transition-[color,background-color,border-color,box-shadow] duration-(--motion-press) ease-out outline-none hover:bg-muted hover:text-foreground focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring focus-visible:outline-solid disabled:pointer-events-none disabled:opacity-45 aria-invalid:border-destructive aria-invalid:ring-2 aria-invalid:ring-destructive/40 aria-pressed:bg-sidebar-accent aria-pressed:text-foreground data-[state=on]:bg-sidebar-accent data-[state=on]:text-foreground [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg]:transition-colors [&_svg:not([class*='size-'])]:size-[16px] [&_svg:not([class*='text-'])]:text-icon aria-pressed:[&_svg:not([class*='text-'])]:text-foreground data-[state=on]:[&_svg:not([class*='text-'])]:text-foreground",
  {
    variants: {
      variant: {
        default: "bg-transparent",
        outline:
          "border-hair-strong bg-transparent aria-pressed:border-transparent data-[state=on]:border-transparent",
        // Design System SegmentedControl item: a muted 5px segment on the fill track
        // (the track comes from ToggleGroup); the chosen segment sits on the
        // raised surface with a hairline and the control shadow.
        segmented:
          "bg-transparent hover:bg-transparent aria-pressed:bg-popover aria-pressed:shadow-control aria-pressed:inset-ring aria-pressed:inset-ring-foreground/7 data-[state=on]:bg-popover data-[state=on]:shadow-control data-[state=on]:inset-ring data-[state=on]:inset-ring-foreground/7",
      },
      size: {
        default:
          "h-[28px] min-w-[28px] px-3 has-data-[icon=inline-end]:pr-2.5 has-data-[icon=inline-start]:pl-2.5",
        sm: "h-[24px] min-w-[24px] gap-1 rounded-control-sm px-2.5 text-xs has-data-[icon=inline-end]:pr-2 has-data-[icon=inline-start]:pl-2 [&_svg:not([class*='size-'])]:size-[14px]",
        lg: "h-[32px] min-w-[32px] px-3.5 text-base has-data-[icon=inline-end]:pr-3 has-data-[icon=inline-start]:pl-3",
      },
    },
    compoundVariants: [
      // Radius lives here, not in the base or sizes: cn does not know the
      // custom rounded-control-sm, so a rounded-md beside it would win.
      {
        variant: ["default", "outline"],
        size: ["default", "lg"],
        className: "rounded-md",
      },
      // Segments are 4px shorter than the track they sit in.
      {
        variant: "segmented",
        size: "default",
        className: "h-[24px] min-w-[24px] gap-1 rounded-control-sm",
      },
      {
        variant: "segmented",
        size: "sm",
        className: "h-[20px] min-w-[20px] px-2.5",
      },
      {
        variant: "segmented",
        size: "lg",
        className: "h-[28px] min-w-[28px] rounded-control-sm",
      },
    ],
    defaultVariants: {
      variant: "default",
      size: "default",
    },
  },
);

function Toggle({
  className,
  variant = "default",
  size = "default",
  ...props
}: TogglePrimitive.Props & VariantProps<typeof toggleVariants>) {
  return (
    <TogglePrimitive
      data-slot="toggle"
      className={cn(toggleVariants({ variant, size, className }))}
      {...props}
    />
  );
}

export { Toggle, toggleVariants };
