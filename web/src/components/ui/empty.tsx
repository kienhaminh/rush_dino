import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";

const emptyVariants = cva(
  "flex w-full min-w-0 flex-1 flex-col items-center justify-center gap-4 rounded-xl border-dashed px-6 py-8 text-center text-base text-balance",
  {
    variants: {
      variant: {
        default: "",
        outline: "border border-border",
        plain: "rounded-none border-0",
      },
      size: {
        default: "",
        lg: "min-h-60 py-8 max-md:px-4",
      },
    },
    defaultVariants: {
      variant: "default",
      size: "default",
    },
  },
);

function Empty({
  className,
  variant = "default",
  size = "default",
  ...props
}: React.ComponentProps<"div"> & VariantProps<typeof emptyVariants>) {
  return (
    <div
      data-slot="empty"
      data-variant={variant}
      data-size={size}
      className={cn(emptyVariants({ variant, size, className }))}
      {...props}
    />
  );
}

function EmptyHeader({
  className,
  size = "default",
  ...props
}: React.ComponentProps<"div"> & {
  size?: "default" | "lg";
}) {
  return (
    <div
      data-slot="empty-header"
      data-size={size}
      className={cn(
        "flex max-w-sm flex-col items-center gap-1.5",
        size === "lg" && "max-w-[440px]",
        className,
      )}
      {...props}
    />
  );
}

const emptyMediaVariants = cva(
  "mb-2.5 flex shrink-0 items-center justify-center [&_svg]:pointer-events-none [&_svg]:shrink-0",
  {
    variants: {
      variant: {
        default: "bg-transparent",
        icon: "flex size-12 shrink-0 items-center justify-center rounded-xl border border-border bg-card text-foreground [&_svg:not([class*='size-'])]:size-5",
      },
    },
    defaultVariants: {
      variant: "default",
    },
  },
);

function EmptyMedia({
  className,
  variant = "default",
  ...props
}: React.ComponentProps<"div"> & VariantProps<typeof emptyMediaVariants>) {
  return (
    <div
      data-slot="empty-icon"
      data-variant={variant}
      className={cn(emptyMediaVariants({ variant, className }))}
      {...props}
    />
  );
}

function EmptyTitle({
  className,
  size = "default",
  ...props
}: React.ComponentProps<"div"> & {
  size?: "default" | "lg";
}) {
  return (
    <div
      data-slot="empty-title"
      data-size={size}
      className={cn(
        "text-lg font-medium text-foreground",
        size === "lg" && "text-2xl leading-tight font-semibold",
        className,
      )}
      {...props}
    />
  );
}

function EmptyDescription({
  className,
  variant = "default",
  ...props
}: React.ComponentProps<"p"> & {
  variant?: "default" | "lead";
}) {
  return (
    <div
      data-slot="empty-description"
      data-variant={variant}
      className={cn(
        "text-base text-muted-foreground [&>a]:underline [&>a]:underline-offset-4 [&>a:hover]:text-primary",
        variant === "lead" && "text-base leading-6 text-foreground",
        className,
      )}
      {...props}
    />
  );
}

function EmptyContent({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="empty-content"
      className={cn(
        "flex w-full max-w-sm min-w-0 flex-col items-center gap-2.5 text-sm text-balance",
        className,
      )}
      {...props}
    />
  );
}

export {
  Empty,
  EmptyHeader,
  EmptyTitle,
  EmptyDescription,
  EmptyContent,
  EmptyMedia,
};
