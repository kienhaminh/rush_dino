import { mergeProps } from "@base-ui/react/merge-props";
import { useRender } from "@base-ui/react/use-render";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";

// Design System Badge: a 20px tag with 5px corners, 12px medium label. Neutral (fill face,
// muted label) unless the colour means something: attention, positive and
// destructive sit their status colour on its surface; outline is a border
// ring. Blue is never a badge face.
const badgeVariants = cva(
  "group/badge inline-flex h-[20px] w-fit shrink-0 items-center justify-center gap-1 overflow-hidden rounded-control-sm border border-transparent px-1.75 text-xs [line-height:normal] font-medium whitespace-nowrap transition-colors duration-(--motion-press) ease-out outline-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring focus-visible:outline-solid has-data-[icon=inline-end]:pr-1.5 has-data-[icon=inline-start]:pl-1.5 aria-invalid:border-destructive [&>svg]:pointer-events-none [&>svg]:size-[12px]!",
  {
    variants: {
      variant: {
        default:
          "bg-muted text-muted-foreground [a]:hover:bg-sidebar-accent [a]:hover:text-foreground",
        secondary:
          "bg-muted text-muted-foreground [a]:hover:bg-sidebar-accent [a]:hover:text-foreground",
        attention: "bg-attention-surface text-attention",
        positive: "bg-success-surface text-success",
        // Alias of positive.
        success: "bg-success-surface text-success",
        destructive: "bg-danger-surface text-destructive",
        outline:
          "border-hair-strong text-muted-foreground [a]:hover:bg-muted [a]:hover:text-foreground",
        ghost: "text-muted-foreground hover:bg-muted hover:text-foreground",
        link: "text-muted-foreground hover:text-foreground",
      },
    },
    defaultVariants: {
      variant: "default",
    },
  },
);

function Badge({
  className,
  variant = "default",
  render,
  ...props
}: useRender.ComponentProps<"span"> & VariantProps<typeof badgeVariants>) {
  return useRender({
    defaultTagName: "span",
    props: mergeProps<"span">(
      {
        className: cn(badgeVariants({ variant }), className),
      },
      props,
    ),
    render,
    state: {
      slot: "badge",
      variant,
    },
  });
}

export { Badge, badgeVariants };
