import { Button as ButtonPrimitive } from "@base-ui/react/button";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";

// Design System Button: labelled buttons are 6px rectangles (5px at sm and
// xs) on the 24/28/32 scale. default is the inverse button (the one primary per view);
// outline/secondary/soft/tint share the surface face with a hairline ring,
// fill on hover, selection on press; ghost reads muted. Blue never fills a
// button: it is only the 2px focus outline. Icon buttons are square ghosts.
const buttonVariants = cva(
  "group/button inline-flex shrink-0 items-center justify-center border border-transparent bg-clip-padding text-sm [line-height:normal] font-medium whitespace-nowrap transition-[color,background-color,border-color,box-shadow] duration-(--motion-press) ease-out outline-none select-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring focus-visible:outline-solid disabled:pointer-events-none disabled:opacity-45 aria-disabled:pointer-events-none aria-disabled:opacity-45 aria-invalid:border-destructive aria-invalid:ring-2 aria-invalid:ring-destructive/40 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-[16px]",
  {
    variants: {
      variant: {
        default:
          "bg-primary text-primary-foreground hover:bg-primary-hover active:bg-primary-hover aria-expanded:bg-primary-hover",
        // outline, secondary, soft and tint are one look: the surface face.
        outline:
          "border-hair-strong bg-card text-foreground hover:bg-muted active:bg-sidebar-accent aria-expanded:bg-muted",
        secondary:
          "border-hair-strong bg-card text-foreground hover:bg-muted active:bg-sidebar-accent aria-expanded:bg-muted",
        soft: "border-hair-strong bg-card text-foreground hover:bg-muted active:bg-sidebar-accent aria-expanded:bg-muted",
        tint: "border-hair-strong bg-card text-foreground hover:bg-muted active:bg-sidebar-accent aria-expanded:bg-muted",
        ghost:
          "text-muted-foreground hover:bg-muted hover:text-foreground active:bg-sidebar-accent active:text-foreground aria-expanded:bg-muted aria-expanded:text-foreground",
        // Hover deepens the danger tint (the Design System's 8% ink overlay).
        destructive:
          "bg-danger-surface text-destructive hover:bg-destructive/15 active:bg-destructive/20",
        link: "text-muted-foreground hover:text-foreground",
        // The workspace rail: an icon ghost on chrome; the current page is a
        // canvas face in a hairline ring.
        rail: "text-icon hover:bg-muted hover:text-foreground aria-[current=page]:bg-background aria-[current=page]:text-foreground aria-[current=page]:ring-1 aria-[current=page]:ring-hair-strong",
      },
      size: {
        default:
          "h-[28px] gap-1.5 rounded-md px-3 has-data-[icon=inline-end]:pr-2.5 has-data-[icon=inline-start]:pl-2.5",
        // The radius is set per size (not in the base): cn does not know the
        // custom rounded-control-sm, so a base rounded-md would win over it.
        // Kept at 20px for dense rows; otherwise drawn like sm.
        xs: "h-[20px] gap-1 rounded-control-sm px-2 text-xs has-data-[icon=inline-end]:pr-1.5 has-data-[icon=inline-start]:pl-1.5 [&_svg:not([class*='size-'])]:size-[12px]",
        sm: "h-[24px] gap-1 rounded-control-sm px-2.5 text-xs has-data-[icon=inline-end]:pr-2 has-data-[icon=inline-start]:pl-2 [&_svg:not([class*='size-'])]:size-[14px]",
        lg: "h-[32px] gap-1.5 rounded-md px-4 text-base has-data-[icon=inline-end]:pr-3 has-data-[icon=inline-start]:pl-3",
        row: "h-auto min-h-8 w-full justify-start gap-2 rounded-md px-2.5 py-1.5 text-left whitespace-normal",
        inline:
          "h-auto w-auto justify-start rounded-none px-0 py-0 text-left font-normal whitespace-normal",
        icon: "size-[28px] rounded-md",
        "icon-xs":
          "size-[20px] rounded-control-sm [&_svg:not([class*='size-'])]:size-[12px]",
        "icon-sm":
          "size-[24px] rounded-control-sm [&_svg:not([class*='size-'])]:size-[14px]",
        "icon-lg": "size-[32px] rounded-md",
      },
    },
    compoundVariants: [
      // The inverse button carries 2px more side padding than the others.
      { variant: "default", size: "default", className: "px-3.5" },
      // Links sit inline: no face, no height.
      {
        variant: "link",
        size: ["default", "xs", "sm", "lg"],
        className:
          "h-auto gap-1 px-0 has-data-[icon=inline-end]:pr-0 has-data-[icon=inline-start]:pl-0 [&_svg:not([class*='size-'])]:size-[14px]",
      },
      // Icon buttons on a neutral face take the icon colour, text on hover.
      {
        variant: ["ghost", "outline", "secondary", "soft", "tint"],
        size: ["icon", "icon-xs", "icon-sm", "icon-lg"],
        className: "text-icon hover:text-foreground",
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
