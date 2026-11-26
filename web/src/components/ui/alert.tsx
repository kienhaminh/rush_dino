import * as React from "react";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";

const alertVariants = cva(
  "group/alert relative grid w-full gap-y-0.75 rounded-lg border px-3.5 py-3 text-left text-sm has-data-[slot=alert-action]:relative has-data-[slot=alert-action]:pr-18 has-[>svg]:grid-cols-[auto_1fr] has-[>svg]:gap-x-2.5 *:[svg]:row-span-2 *:[svg]:translate-y-0.5 *:[svg]:text-current *:[svg:not([class*='size-'])]:size-[16px]",
  {
    variants: {
      variant: {
        default: "border-transparent bg-item text-card-foreground",
        destructive:
          "border-transparent bg-danger-surface text-destructive *:[svg]:text-current",
      },
      appearance: {
        boxed: "",
        inline:
          "gap-x-2 gap-y-1 rounded-none border-0 bg-transparent px-0 py-1 has-data-[slot=alert-action]:pr-0 *:data-[slot=button]:justify-self-start",
      },
    },
    compoundVariants: [
      {
        variant: "destructive",
        appearance: "inline",
        className: "*:data-[slot=alert-description]:text-destructive/90",
      },
    ],
    defaultVariants: {
      variant: "default",
      appearance: "boxed",
    },
  },
);

function Alert({
  className,
  variant,
  appearance = "boxed",
  ...props
}: React.ComponentProps<"div"> & VariantProps<typeof alertVariants>) {
  return (
    <div
      data-slot="alert"
      data-appearance={appearance}
      role="alert"
      className={cn(alertVariants({ variant, appearance }), className)}
      {...props}
    />
  );
}

function AlertTitle({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="alert-title"
      className={cn(
        "font-medium group-has-[>svg]/alert:col-start-2 [&_a]:underline [&_a]:underline-offset-3 [&_a]:hover:text-foreground",
        className,
      )}
      {...props}
    />
  );
}

function AlertDescription({
  className,
  ...props
}: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="alert-description"
      className={cn(
        "text-sm text-balance text-muted-foreground group-has-[>svg]/alert:col-start-2 md:text-pretty [&_a]:underline [&_a]:underline-offset-3 [&_a]:hover:text-foreground [&_p:not(:last-child)]:mb-4",
        className,
      )}
      {...props}
    />
  );
}

function AlertAction({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="alert-action"
      className={cn(
        "absolute top-2 right-2 group-data-[appearance=inline]/alert:static group-data-[appearance=inline]/alert:col-span-full group-data-[appearance=inline]/alert:mt-2",
        className,
      )}
      {...props}
    />
  );
}

export { Alert, AlertTitle, AlertDescription, AlertAction };
