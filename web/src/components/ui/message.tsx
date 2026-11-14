import * as React from "react";
import { cn } from "cn";

function MessageGroup({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="message-group"
      className={cn("flex min-w-0 flex-col gap-3", className)}
      {...props}
    />
  );
}

function Message({
  className,
  align = "start",
  ...props
}: React.ComponentProps<"div"> & { align?: "start" | "end" }) {
  return (
    <div
      data-slot="message"
      data-align={align}
      className={cn(
        "group/message relative flex w-full min-w-0 gap-2 text-sm outline-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring data-[align=end]:flex-row-reverse",
        className,
      )}
      {...props}
    />
  );
}

function MessageAvatar({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="message-avatar"
      className={cn(
        "-mt-px flex w-fit min-w-8 shrink-0 items-center justify-center self-start overflow-hidden rounded-full bg-muted",
        className,
      )}
      {...props}
    />
  );
}

function MessageContent({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="message-content"
      className={cn(
        "flex w-full min-w-0 flex-col gap-1 wrap-break-word has-[[data-compact=true]]:gap-0 group-data-[align=end]/message:*:data-slot:self-end",
        className,
      )}
      {...props}
    />
  );
}

function MessageHeader({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="message-header"
      className={cn(
        "flex min-h-[18px] max-w-full min-w-0 items-baseline gap-2 text-sm font-medium text-foreground",
        className,
      )}
      {...props}
    />
  );
}

function MessageFooter({
  className,
  compact = false,
  ...props
}: React.ComponentProps<"div"> & { compact?: boolean }) {
  return (
    <div
      data-slot="message-footer"
      data-compact={compact || undefined}
      className={cn(
        "flex max-w-full min-h-6 min-w-0 items-center gap-1 px-0 text-xs font-normal text-subtle-foreground opacity-0 transition-opacity duration-150 data-[pinned]:opacity-100 group-hover/message:opacity-100 group-focus-within/message:opacity-100 max-md:opacity-100 group-data-[align=start]/message:-ml-1 group-data-[align=end]/message:-mr-1 group-data-[align=end]/message:justify-end",
        compact &&
          "max-h-0 min-h-0 overflow-hidden group-hover/message:max-h-6 group-hover/message:min-h-6 group-hover/message:overflow-visible group-focus-within/message:max-h-6 group-focus-within/message:min-h-6 group-focus-within/message:overflow-visible data-[pinned]:max-h-none data-[pinned]:min-h-6 data-[pinned]:overflow-visible",
        className,
      )}
      {...props}
    />
  );
}

export {
  MessageGroup,
  Message,
  MessageAvatar,
  MessageContent,
  MessageFooter,
  MessageHeader,
};
