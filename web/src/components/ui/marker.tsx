import * as React from "react";
import { mergeProps } from "@base-ui/react/merge-props";
import { useRender } from "@base-ui/react/use-render";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";

// A one-line note in the transcript (Design System Marker): 13 px text-muted
// with a 14 px icon-coloured glyph; separator draws border hairlines either
// side of 12 px text-subtle; a link or button marker fills on hover.
const markerVariants = cva(
  "group/marker relative flex min-h-6 w-full items-center gap-1.5 text-left text-sm text-muted-foreground [&_svg:not([class*='size-'])]:size-[14px] [&>svg]:shrink-0 [&>svg:not([class*='text-'])]:text-icon [a,button]:-mx-1.5 [a,button]:w-[calc(100%_+_12px)] [a,button]:rounded-sm [a,button]:px-1.5 [a,button]:transition-colors [a,button]:duration-150 [a,button]:outline-none [a,button]:hover:bg-muted [a,button]:hover:text-foreground [a,button]:focus-visible:outline-2 [a,button]:focus-visible:outline-offset-2 [a,button]:focus-visible:outline-ring",
  {
    variants: {
      variant: {
        default: "",
        separator:
          "justify-center gap-3 text-xs text-subtle-foreground before:h-px before:min-w-4 before:flex-1 before:bg-border after:h-px after:min-w-4 after:flex-1 after:bg-border",
        border: "border-b border-border pb-2",
      },
    },
  },
);

function Marker({
  className,
  variant = "default",
  render,
  ...props
}: useRender.ComponentProps<"div"> & VariantProps<typeof markerVariants>) {
  return useRender({
    defaultTagName: "div",
    props: mergeProps<"div">(
      {
        className: cn(markerVariants({ variant, className })),
      },
      props,
    ),
    render,
    state: {
      slot: "marker",
      variant,
    },
  });
}

function MarkerIcon({ className, ...props }: React.ComponentProps<"span">) {
  return (
    <span
      data-slot="marker-icon"
      aria-hidden="true"
      className={cn(
        "inline-grid size-3.5 shrink-0 place-items-center text-icon [&_svg:not([class*='size-'])]:size-[14px]",
        className,
      )}
      {...props}
    />
  );
}

function MarkerContent({ className, ...props }: React.ComponentProps<"span">) {
  return (
    <span
      data-slot="marker-content"
      className={cn(
        "min-w-0 wrap-break-word group-data-[variant=separator]/marker:flex-none group-data-[variant=separator]/marker:text-center *:[a]:underline *:[a]:underline-offset-3 *:[a]:hover:text-foreground *:[b,strong]:font-medium *:[b,strong]:text-foreground",
        className,
      )}
      {...props}
    />
  );
}

export { Marker, MarkerIcon, MarkerContent, markerVariants };
