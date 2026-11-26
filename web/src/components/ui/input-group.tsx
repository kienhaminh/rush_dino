import * as React from "react";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";

const inputGroupVariants = cva(
  "group/input-group relative flex h-7 w-full min-w-0 items-center rounded-lg border border-hair-strong bg-background text-sm text-foreground transition-[border-color,box-shadow] outline-none hover:border-input in-data-[slot=combobox-content]:focus-within:ring-0 in-data-[slot=combobox-content]:focus-within:border-border has-[[data-slot=input-group-control]:disabled]:cursor-not-allowed has-[[data-slot=input-group-control]:disabled]:opacity-50 has-[[data-slot=input-group-control]:focus-visible]:border-signal has-[[data-slot=input-group-control]:focus-visible]:ring-3 has-[[data-slot=input-group-control]:focus-visible]:ring-signal/25 has-[[data-slot][aria-invalid=true]]:border-destructive has-[[data-slot][aria-invalid=true]]:ring-3 has-[[data-slot][aria-invalid=true]]:ring-destructive/18 has-[>[data-align=block-end]]:h-auto has-[>[data-align=block-end]]:flex-col has-[>[data-align=block-start]]:h-auto has-[>[data-align=block-start]]:flex-col has-[>textarea]:h-auto has-[>[data-align=block-end]]:[&>input]:pt-3 has-[>[data-align=block-start]]:[&>input]:pb-3 has-[>[data-align=inline-end]]:[&>input]:pr-2 has-[>[data-align=inline-start]]:[&>input]:pl-2",
  {
    variants: {
      variant: {
        default: "",
        composer:
          "h-auto flex-col items-stretch gap-0 rounded-xl border-0 bg-card px-2.5 py-2 shadow-none ring-1 ring-hair-strong focus-within:ring-input has-[[data-slot=input-group-control]:focus-visible]:ring-1 has-[[data-slot=input-group-control]:focus-visible]:ring-input",
      },
    },
    defaultVariants: {
      variant: "default",
    },
  },
);

function InputGroup({
  className,
  variant = "default",
  ...props
}: React.ComponentProps<"div"> & VariantProps<typeof inputGroupVariants>) {
  return (
    <div
      data-slot="input-group"
      data-variant={variant}
      role="group"
      className={cn(inputGroupVariants({ variant }), className)}
      {...props}
    />
  );
}

const inputGroupAddonVariants = cva(
  "flex h-auto cursor-text items-center justify-center gap-1.5 py-1.5 text-sm text-subtle-foreground whitespace-nowrap select-none group-data-[disabled=true]/input-group:opacity-50 [&>kbd]:rounded-sm [&>svg]:text-icon [&>svg:not([class*='size-'])]:size-[16px]",
  {
    variants: {
      align: {
        "inline-start":
          "order-first pl-2.5 has-[>button]:ml-[-0.3rem] has-[>kbd]:ml-[-0.15rem]",
        "inline-end":
          "order-last pr-2.5 has-[>button]:mr-[-0.3rem] has-[>kbd]:mr-[-0.15rem]",
        "block-start":
          "order-first w-full justify-start px-2.5 pt-2 text-xs group-has-[>input]/input-group:pt-2 [.border-b]:pb-2",
        "block-end":
          "order-last w-full justify-start gap-1 px-1.5 pt-1 pb-1.5 group-has-[>input]/input-group:pb-1.5 [.border-t]:pt-2",
      },
    },
    defaultVariants: {
      align: "inline-start",
    },
  },
);

function InputGroupAddon({
  className,
  align = "inline-start",
  ...props
}: React.ComponentProps<"div"> & VariantProps<typeof inputGroupAddonVariants>) {
  return (
    <div
      role="group"
      data-slot="input-group-addon"
      data-align={align}
      className={cn(
        inputGroupAddonVariants({ align }),
        "group-data-[variant=composer]/input-group:mt-1 group-data-[variant=composer]/input-group:w-full group-data-[variant=composer]/input-group:gap-1.5 group-data-[variant=composer]/input-group:p-0",
        className,
      )}
      onClick={(e) => {
        if ((e.target as HTMLElement).closest("button")) {
          return;
        }
        e.currentTarget.parentElement?.querySelector("input")?.focus();
      }}
      {...props}
    />
  );
}

const inputGroupButtonVariants = cva(
  "flex items-center gap-2 text-sm shadow-none",
  {
    variants: {
      size: {
        xs: "h-6 gap-1 rounded-md px-1.5 [&>svg:not([class*='size-'])]:size-[16px]",
        sm: "",
        "icon-xs": "p-0 has-[>svg]:p-0",
        "icon-sm": "p-0 has-[>svg]:p-0",
      },
    },
    defaultVariants: {
      size: "xs",
    },
  },
);

function InputGroupButton({
  className,
  type = "button",
  variant = "ghost",
  size = "xs",
  ...props
}: Omit<React.ComponentProps<typeof Button>, "size" | "type"> &
  VariantProps<typeof inputGroupButtonVariants> & {
    type?: "button" | "submit" | "reset";
  }) {
  return (
    <Button
      type={type}
      data-size={size}
      size={
        size === "icon-xs"
          ? "icon-sm"
          : size === "icon-sm"
            ? "icon-lg"
            : "default"
      }
      variant={variant}
      className={cn(inputGroupButtonVariants({ size }), className)}
      {...props}
    />
  );
}

function InputGroupText({ className, ...props }: React.ComponentProps<"span">) {
  return (
    <span
      className={cn(
        "flex items-center gap-1.5 text-sm text-subtle-foreground [&_svg]:pointer-events-none [&_svg]:text-icon [&_svg:not([class*='size-'])]:size-[16px]",
        className,
      )}
      {...props}
    />
  );
}

function InputGroupInput({
  className,
  ...props
}: React.ComponentProps<"input">) {
  return (
    <Input
      data-slot="input-group-control"
      className={cn(
        "flex-1 rounded-none border-0 bg-transparent shadow-none ring-0 inset-ring-0 focus-visible:ring-0 focus-visible:inset-ring-0 disabled:opacity-100 aria-invalid:ring-0 aria-invalid:inset-ring-0",
        className,
      )}
      {...props}
    />
  );
}

function InputGroupTextarea({
  className,
  ...props
}: React.ComponentProps<"textarea">) {
  return (
    <Textarea
      data-slot="input-group-control"
      className={cn(
        "flex-1 resize-none rounded-none border-0 bg-transparent py-2 shadow-none ring-0 inset-ring-0 focus-visible:ring-0 focus-visible:inset-ring-0 disabled:opacity-100 aria-invalid:ring-0 aria-invalid:inset-ring-0 group-data-[variant=composer]/input-group:mr-2 group-data-[variant=composer]/input-group:ml-px group-data-[variant=composer]/input-group:mt-1.5 group-data-[variant=composer]/input-group:mb-0 group-data-[variant=composer]/input-group:w-[calc(100%-9px)] group-data-[variant=composer]/input-group:min-h-[27px] group-data-[variant=composer]/input-group:max-h-[150px] group-data-[variant=composer]/input-group:flex-none group-data-[variant=composer]/input-group:px-1 group-data-[variant=composer]/input-group:pt-0.5 group-data-[variant=composer]/input-group:pb-1 group-data-[variant=composer]/input-group:text-sm group-data-[variant=composer]/input-group:leading-snug group-data-[variant=composer]/input-group:[scrollbar-width:none]",
        className,
      )}
      {...props}
    />
  );
}

export {
  InputGroup,
  InputGroupAddon,
  InputGroupButton,
  InputGroupText,
  InputGroupInput,
  InputGroupTextarea,
};
