import { Tabs as TabsPrimitive } from "@base-ui/react/tabs";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";

function Tabs({
  className,
  orientation = "horizontal",
  spacing = "default",
  ...props
}: TabsPrimitive.Root.Props & {
  spacing?: "default" | "none";
}) {
  return (
    <TabsPrimitive.Root
      data-slot="tabs"
      data-orientation={orientation}
      data-spacing={spacing}
      className={cn(
        "group/tabs flex gap-2 data-horizontal:flex-col data-[spacing=none]:gap-0",
        className,
      )}
      {...props}
    />
  );
}

// Design System Tabs: pill tabs, 32px tall, 14px medium muted labels; the
// active tab sits on a selection pill in text. line drops the pill for a
// 2px text underline over a border baseline (36px). Tabs are never blue.
const tabsListVariants = cva(
  "group/tabs-list inline-flex w-fit items-center justify-center gap-1 text-muted-foreground group-data-vertical/tabs:h-fit group-data-vertical/tabs:flex-col group-data-vertical/tabs:items-stretch",
  {
    variants: {
      variant: {
        default: "bg-transparent group-data-horizontal/tabs:h-[32px]",
        line: "gap-0.5 rounded-none bg-transparent group-data-horizontal/tabs:h-[36px] border-hair group-data-horizontal/tabs:border-b group-data-vertical/tabs:border-r",
      },
    },
    defaultVariants: {
      variant: "default",
    },
  },
);

function TabsList({
  className,
  variant = "default",
  wrap = false,
  ...props
}: TabsPrimitive.List.Props &
  VariantProps<typeof tabsListVariants> & {
    wrap?: boolean;
  }) {
  return (
    <TabsPrimitive.List
      data-slot="tabs-list"
      data-variant={variant}
      data-wrap={wrap || undefined}
      className={cn(
        tabsListVariants({ variant }),
        wrap && "max-w-full flex-wrap justify-start",
        className,
      )}
      {...props}
    />
  );
}

/** `iconOnly` makes a square 32px tab for a lone icon; give it an aria-label. */
function TabsTrigger({
  className,
  iconOnly = false,
  ...props
}: TabsPrimitive.Tab.Props & { iconOnly?: boolean }) {
  return (
    <TabsPrimitive.Tab
      data-slot="tabs-trigger"
      className={cn(
        "relative inline-flex h-full flex-1 items-center justify-center gap-2 rounded-full px-3.5 text-base [line-height:normal] font-medium whitespace-nowrap text-muted-foreground transition-[color,background-color] duration-(--motion-press) ease-out outline-none group-data-vertical/tabs:h-[32px] group-data-vertical/tabs:flex-none group-data-vertical/tabs:w-full group-data-vertical/tabs:justify-start hover:text-foreground focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring focus-visible:outline-solid disabled:pointer-events-none disabled:opacity-45 has-data-[icon=inline-end]:pr-3 has-data-[icon=inline-start]:pl-3 aria-disabled:pointer-events-none aria-disabled:opacity-45 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-[16px]",
        "data-active:bg-sidebar-accent data-active:text-foreground",
        iconOnly &&
          "size-[32px] px-0 group-data-vertical/tabs:w-[32px] group-data-vertical/tabs:justify-center",
        "group-data-[variant=line]/tabs-list:rounded-none group-data-[variant=line]/tabs-list:bg-transparent group-data-[variant=line]/tabs-list:data-active:bg-transparent",
        "after:absolute after:rounded-sm after:bg-foreground after:opacity-0 after:transition-opacity after:duration-(--motion-press) group-data-horizontal/tabs:after:inset-x-3.5 group-data-horizontal/tabs:after:bottom-0 group-data-horizontal/tabs:after:h-0.5 group-data-vertical/tabs:after:inset-y-1.5 group-data-vertical/tabs:after:right-0 group-data-vertical/tabs:after:w-0.5 group-data-[variant=line]/tabs-list:data-active:after:opacity-100",
        className,
      )}
      {...props}
    />
  );
}

function TabsContent({ className, ...props }: TabsPrimitive.Panel.Props) {
  return (
    <TabsPrimitive.Panel
      data-slot="tabs-content"
      className={cn("flex-1 text-sm outline-none", className)}
      {...props}
    />
  );
}

export { Tabs, TabsList, TabsTrigger, TabsContent, tabsListVariants };
