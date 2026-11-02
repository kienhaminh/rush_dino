import { Accordion as AccordionPrimitive } from "@base-ui/react/accordion";
import { cn } from "cn";
import { ChevronDownIcon } from "lucide-react";

function Accordion({ className, ...props }: AccordionPrimitive.Root.Props) {
  return (
    <AccordionPrimitive.Root
      data-slot="accordion"
      className={cn("flex w-full flex-col", className)}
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
        "group/accordion-item not-last:border-b",
        variant === "card" && "overflow-hidden rounded-lg border bg-card",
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
          "group/accordion-trigger relative flex flex-1 items-start justify-between rounded-lg border border-transparent py-2.5 text-left text-sm font-medium transition-all outline-none hover:underline focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring/65 focus-visible:after:border-ring aria-disabled:pointer-events-none aria-disabled:opacity-50 not-has-[[data-slot=accordion-trigger-summary]]:**:data-[slot=accordion-trigger-icon]:ml-auto **:data-[slot=accordion-trigger-icon]:size-[16px] **:data-[slot=accordion-trigger-icon]:text-muted-foreground group-data-[variant=card]/accordion-item:items-center group-data-[variant=card]/accordion-item:gap-1.5 group-data-[variant=card]/accordion-item:px-2.5 group-data-[variant=card]/accordion-item:py-2.25 group-data-[variant=card]/accordion-item:text-xs group-data-[variant=card]/accordion-item:hover:no-underline **:data-[slot=accordion-trigger-summary]:ml-auto **:data-[slot=accordion-trigger-summary]:text-xs **:data-[slot=accordion-trigger-summary]:font-normal **:data-[slot=accordion-trigger-summary]:text-muted-foreground **:data-[slot=accordion-trigger-summary]:whitespace-nowrap group-data-[variant=card]/accordion-item:**:data-[slot=accordion-trigger-icon]:size-[12px] group-data-[variant=card]/accordion-item:**:data-[slot=accordion-trigger-icon]:text-muted-foreground",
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
      className="grid grid-rows-[1fr] overflow-hidden text-sm opacity-100 transition-[grid-template-rows,opacity] duration-200 ease-out data-closed:grid-rows-[0fr] data-closed:opacity-0 data-starting-style:grid-rows-[0fr] data-starting-style:opacity-0 data-ending-style:grid-rows-[0fr] data-ending-style:opacity-0 motion-reduce:transition-none"
      {...props}
    >
      <div className="min-h-0 overflow-hidden">
        <div
          className={cn(
            "pt-0 pb-2.5 [&_a]:underline [&_a]:underline-offset-3 [&_a]:hover:text-foreground [&_p:not(:last-child)]:mb-4 group-data-[variant=card]/accordion-item:px-2.5 group-data-[variant=card]/accordion-item:pb-2.5",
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
