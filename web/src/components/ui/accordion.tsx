import { Accordion as AccordionPrimitive } from "@base-ui/react/accordion";
import { cn } from "cn";
import { ChevronDownIcon } from "lucide-react";

function Accordion({ className, ...props }: AccordionPrimitive.Root.Props) {
  return (
    <AccordionPrimitive.Root
      data-slot="accordion"
      className={cn("flex w-full flex-col text-base", className)}
      {...props}
    />
  );
}

function AccordionItem({
  className,
  variant = "default",
  ...props
}: AccordionPrimitive.Item.Props & {
  variant?: "default" | "card";
}) {
  return (
    <AccordionPrimitive.Item
      data-slot="accordion-item"
      data-variant={variant}
      className={cn(
        "group/accordion-item not-last:border-b not-last:border-border",
        variant === "card" &&
          "overflow-hidden rounded-xl border border-border bg-card",
        className,
      )}
      {...props}
    />
  );
}

function AccordionTrigger({
  className,
  children,
  ...props
}: AccordionPrimitive.Trigger.Props) {
  return (
    <AccordionPrimitive.Header className="flex">
      <AccordionPrimitive.Trigger
        data-slot="accordion-trigger"
        className={cn(
          "group/accordion-trigger relative flex min-h-10 flex-1 items-center gap-2.5 rounded-sm py-2 text-left text-base font-medium text-foreground transition-colors outline-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring aria-disabled:pointer-events-none aria-disabled:opacity-50 [&>svg]:size-4 [&>svg]:shrink-0 [&>svg]:text-icon not-has-[[data-slot=accordion-trigger-summary]]:**:data-[slot=accordion-trigger-icon]:ml-auto **:data-[slot=accordion-trigger-icon]:size-4 **:data-[slot=accordion-trigger-icon]:text-icon hover:**:data-[slot=accordion-trigger-icon]:text-foreground group-data-[variant=card]/accordion-item:px-3.5 **:data-[slot=accordion-trigger-summary]:ml-auto **:data-[slot=accordion-trigger-summary]:text-sm **:data-[slot=accordion-trigger-summary]:font-normal **:data-[slot=accordion-trigger-summary]:text-subtle-foreground **:data-[slot=accordion-trigger-summary]:tabular-nums **:data-[slot=accordion-trigger-summary]:whitespace-nowrap",
          className,
        )}
        {...props}
      >
        {children}
        <ChevronDownIcon
          data-slot="accordion-trigger-icon"
          className="pointer-events-none shrink-0 transition-transform duration-200 ease-out group-aria-expanded/accordion-trigger:rotate-180 motion-reduce:transition-none"
        />
      </AccordionPrimitive.Trigger>
    </AccordionPrimitive.Header>
  );
}

function AccordionContent({
  className,
  children,
  ...props
}: AccordionPrimitive.Panel.Props) {
  return (
    <AccordionPrimitive.Panel
      data-slot="accordion-content"
      className="grid grid-rows-[1fr] overflow-hidden text-base opacity-100 transition-[grid-template-rows,opacity] duration-200 ease-out data-closed:grid-rows-[0fr] data-closed:opacity-0 data-starting-style:grid-rows-[0fr] data-starting-style:opacity-0 data-ending-style:grid-rows-[0fr] data-ending-style:opacity-0 motion-reduce:transition-none"
      {...props}
    >
      <div className="min-h-0 overflow-hidden">
        <div
          className={cn(
            "pt-0 pb-3 text-muted-foreground [&_a]:underline [&_a]:underline-offset-3 [&_a]:hover:text-foreground [&_p:not(:last-child)]:mb-4 group-data-[variant=card]/accordion-item:px-3.5",
            className,
          )}
        >
          {children}
        </div>
      </div>
    </AccordionPrimitive.Panel>
  );
}

export { Accordion, AccordionItem, AccordionTrigger, AccordionContent };
