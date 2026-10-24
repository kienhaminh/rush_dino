import { mergeProps } from "@base-ui/react/merge-props";
import { useRender } from "@base-ui/react/use-render";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";

// DESIGN.md §5 badges: pill, status-colour label on its surface tint;
// success is outlined.
const badgeVariants = cva(
  "group/badge inline-flex h-[20px] w-fit shrink-0 items-center justify-center gap-1 overflow-hidden rounded-full border border-transparent px-2 text-[11.5px] [line-height:normal] font-medium whitespace-nowrap transition-colors focus-visible:border-ring focus-visible:ring-[1.5px] focus-visible:ring-ring/65 has-data-[icon=inline-end]:pr-1.5 has-data-[icon=inline-start]:pl-1.5 aria-invalid:border-destructive [&>svg]:pointer-events-none [&>svg]:size-3!",
  {
    variants: {
      variant: {
        default: "bg-accent text-accent-foreground [a]:hover:bg-sidebar-accent",
        secondary: "bg-muted text-muted-foreground [a]:hover:bg-sidebar-accent",
        attention: "bg-[var(--attention-surface)] text-[var(--attention)]",
        positive:
          "bg-[color-mix(in_srgb,var(--success-fill)_12%,transparent)] text-[var(--success)]",
        success: "border-[var(--success-fill)] text-[var(--success)]",
        destructive: "bg-[var(--danger-surface)] text-destructive",
        outline:
          "border-border text-foreground [a]:hover:bg-muted [a]:hover:text-muted-foreground",
        ghost: "hover:bg-muted hover:text-muted-foreground",
        link: "text-primary underline-offset-4 hover:underline",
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
