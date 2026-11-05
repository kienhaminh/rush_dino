import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { AsyncContent } from "@/components/AsyncContent";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { request, segment } from "@/lib/http";
import type { Conversation, Run } from "../chat/api";
import { ContextWindow } from "../chat/ContextWindow";
import { MessageTraceButton } from "../chat/MessageTrace";
import { ThinkingTrace } from "../chat/ThinkingTrace";
import { useTurnTrace } from "../chat/useTurnTrace";
import "../chat/runtime-panel.css";

export function TelegramInspector({
  conversation,
  open,
  isMobile,
  onClose,
}: {
  conversation: Conversation;
  open: boolean;
  isMobile: boolean;
  onClose: () => void;
}) {
  const [selected, setSelected] = useState<string | null>(null);
  const runs = useQuery({
    queryKey: ["runs", conversation.id, "recent"],
    queryFn: ({ signal }) =>
      request<{ items: Run[] }>(
        `/api/runs?conversationId=${segment(conversation.id)}&kind=assistant&limit=5`,
        { signal },
      ),
    enabled: open,
    refetchInterval: open ? 3000 : false,
    refetchIntervalInBackground: false,
  });
  const items = runs.data?.items ?? [];
  const run =
    items.find((item) => item.id === selected) ??
    conversation.activeRun ??
    items[0];
  const traceId = run
    ? run.traceId
    : conversation.messages
        .slice()
        .reverse()
        .find((m) => m.traceId)?.traceId;
  const live =
    !!run &&
    ["queued", "running", "awaiting_input", "awaiting_approval"].includes(
      run.state,
    );
  const trace = useTurnTrace(traceId, { enabled: open, live });
  const content = (
    <ScrollArea
      className="min-h-0 flex-1"
      viewportProps={{ "aria-label": "Telegram session details sections" }}
    >
      <div className="flex flex-col gap-3 pr-1">
        <section
          className="rounded-lg border bg-card p-3"
          aria-label="Context window"
        >
          <h2 className="mb-3 text-sm font-medium">Context</h2>
          <ContextWindow conversation={conversation} enabled={open} />
        </section>
        <section
          className="min-w-0 rounded-lg border bg-card p-3"
          aria-label="Agent trace"
        >
          <div className="mb-2 flex items-center justify-between gap-2">
            <h2 className="text-sm font-medium">Agent trace</h2>
            <MessageTraceButton traceId={traceId} />
          </div>
          <AsyncContent
            pending={runs.isPending}
            error={runs.error}
            retry={runs.refetch}
          >
            <div className="flex flex-col gap-1">
              {items.map((item) => (
                <Button
                  key={item.id}
                  variant={item.id === run?.id ? "secondary" : "ghost"}
                  className="h-auto justify-start whitespace-normal text-left"
                  size="sm"
                  onClick={() => setSelected(item.id)}
                >
                  <span className="min-w-0">
                    <span className="line-clamp-2">
                      {item.title || "Telegram reply"}
                    </span>
                    <span className="block text-xs text-muted-foreground">
                      {item.state.replaceAll("_", " ")}
                    </span>
                  </span>
                </Button>
              ))}
            </div>
            {trace ? (
              <ThinkingTrace key={trace.traceId} trace={trace} />
            ) : (
              <p className="runtime-note">
                {traceId ? "Loading trace…" : "No trace available yet."}
              </p>
            )}
            {run?.error && (
              <p role="alert" className="runtime-note">
                {run.error}
              </p>
            )}
          </AsyncContent>
        </section>
      </div>
    </ScrollArea>
  );
  if (isMobile)
    return (
      <Sheet
        open={open}
        onOpenChange={(value) => {
          if (!value) onClose();
        }}
      >
        <SheetContent
          id="telegram-session-details"
          showCloseButton={false}
          size="sm"
        >
          <div className="flex h-full min-h-0 flex-col gap-3">
            <div className="flex items-center justify-between gap-2">
              <SheetTitle>Session details</SheetTitle>
              <Button variant="ghost" size="sm" onClick={onClose}>
                Close
              </Button>
            </div>
            {content}
          </div>
        </SheetContent>
      </Sheet>
    );
  return open ? (
    <aside
      id="telegram-session-details"
      aria-label="Telegram session details"
      className="flex w-[304px] min-h-0 shrink-0 border-l p-3"
    >
      {content}
    </aside>
  ) : null;
}
