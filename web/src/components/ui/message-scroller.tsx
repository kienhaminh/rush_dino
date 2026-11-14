"use client";

import * as React from "react";
import {
  MessageScroller as MessageScrollerPrimitive,
  useMessageScroller,
  useMessageScrollerScrollable,
  useMessageScrollerVisibility,
} from "@shadcn/react/message-scroller";
import { cn } from "cn";

import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { ArrowDownIcon } from "lucide-react";

function MessageScrollerProvider(
  props: React.ComponentProps<typeof MessageScrollerPrimitive.Provider>,
) {
  return <MessageScrollerPrimitive.Provider {...props} />;
}

/* The transcript viewport (Design System MessageScroller): 12 px between
   messages, a 32 px floating pill to jump to the live edge that rises 6 px
   into place. Scroll anchoring belongs to the primitive; this file only
   styles it. */
function MessageScroller({
  className,
  ...props
}: React.ComponentProps<typeof MessageScrollerPrimitive.Root>) {
  return (
    <MessageScrollerPrimitive.Root
      data-slot="message-scroller"
      className={cn(
        "group/message-scroller relative flex size-full min-h-0 flex-col overflow-hidden",
        className,
      )}
      {...props}
    />
  );
}

function MessageScrollerViewport({
  className,
  children,
  ...props
}: React.ComponentProps<typeof MessageScrollerPrimitive.Viewport>) {
  return (
    <ScrollArea
      className="size-full min-h-0 min-w-0"
      viewportProps={{
        role: props.role ?? "region",
        // Share one viewport so anchoring and the scrollbar track the same element.
        render: <MessageScrollerPrimitive.Viewport {...props} />,
        className: cn(
          "min-h-0 min-w-0 scroll-fade-b overscroll-contain contain-content outline-none focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring data-pending-scroll:invisible",
          className,
        ),
      }}
    >
      {children}
    </ScrollArea>
  );
}

function MessageScrollerContent({
  className,
  layout = "default",
  ...props
}: React.ComponentProps<typeof MessageScrollerPrimitive.Content> & {
  layout?: "default" | "transcript";
}) {
  return (
    <MessageScrollerPrimitive.Content
      data-slot="message-scroller-content"
      className={cn(
        "flex h-max min-h-full flex-col",
        layout === "transcript" ? "gap-3 px-6 pb-6 max-md:px-4" : "gap-5",
        className,
      )}
      {...props}
    />
  );
}

function MessageScrollerItem({
  className,
  scrollAnchor = false,
  consecutive = false,
  ...props
}: React.ComponentProps<typeof MessageScrollerPrimitive.Item> & {
  consecutive?: boolean;
}) {
  return (
    <MessageScrollerPrimitive.Item
      data-slot="message-scroller-item"
      data-consecutive={consecutive || undefined}
      scrollAnchor={scrollAnchor}
      className={cn("min-w-0 shrink-0", consecutive && "-mt-2", className)}
      {...props}
    />
  );
}

function MessageScrollerButton({
  direction = "end",
  className,
  children,
  render,
  variant = "secondary",
  size = "icon-sm",
  ...props
}: React.ComponentProps<typeof MessageScrollerPrimitive.Button> &
  Pick<React.ComponentProps<typeof Button>, "variant" | "size">) {
  return (
    <MessageScrollerPrimitive.Button
      data-slot="message-scroller-button"
      data-direction={direction}
      data-variant={variant}
      data-size={size}
      direction={direction}
      className={cn(
        "absolute inset-s-1/2 z-10 size-8 -translate-x-1/2 rounded-full border-0 bg-popover text-foreground shadow-float transition-[translate,opacity,background-color] duration-200 ease-in-out hover:bg-muted hover:text-foreground data-[active=false]:pointer-events-none data-[active=false]:opacity-0 data-[active=true]:translate-y-0 data-[active=true]:opacity-100 data-[direction=end]:bottom-3 data-[direction=end]:data-[active=false]:translate-y-1.5 data-[direction=start]:top-3 data-[direction=start]:data-[active=false]:-translate-y-1.5 rtl:translate-x-1/2 [&_svg]:text-icon data-[direction=start]:[&_svg]:rotate-180",
        className,
      )}
      render={render ?? <Button variant={variant} size={size} />}
      {...props}
    >
      {children ?? (
        <>
          <ArrowDownIcon />
          <span className="sr-only">
            {direction === "end" ? "Scroll to end" : "Scroll to start"}
          </span>
        </>
      )}
    </MessageScrollerPrimitive.Button>
  );
}

export {
  MessageScrollerProvider,
  MessageScroller,
  MessageScrollerViewport,
  MessageScrollerContent,
  MessageScrollerItem,
  MessageScrollerButton,
  useMessageScroller,
  useMessageScrollerScrollable,
  useMessageScrollerVisibility,
};
