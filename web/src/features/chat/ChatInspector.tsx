import { useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import {
  Accordion,
  AccordionItem,
  AccordionTrigger,
  AccordionContent,
} from "@/components/ui/accordion";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { ScrollArea } from "@/components/ui/scroll-area";
import { QuietIcon } from "@/components/QuietIcon";
import { AsyncContent } from "@/components/AsyncContent";
import { request } from "@/lib/http";
import { HostActivity } from "./HostActivity";
import { ContextWindow } from "./ContextWindow";
import { DinoStatusCard } from "./DinoStatusCard";
import { BackgroundWorkDialog } from "../background-work/BackgroundWorkDialog";
import type { Conversation } from "./api";
import "./runtime-panel.css";

type Connector = {
  name: string;
  status: { kind: "connecting" | "connected" | "error"; message?: string };
  tool_count: number;
};
type BackgroundRun = {
  id: string;
  title: string;
  state: string;
  sessionId: string | null;
};
const activeStates = new Set([
  "queued",
  "running",
  "awaiting_approval",
  "awaiting_input",
  "blocked",
]);

function Stack({
  id,
  title,
  summary,
  children,
}: {
  id: string;
  title: string;
  summary?: string;
  children: ReactNode;
}) {
  return (
    <AccordionItem className="mb-2 last:mb-0" value={id} variant="card">
      <AccordionTrigger aria-label={title}>
        <span>{title}</span>
        {summary && (
          <small data-slot="accordion-trigger-summary">{summary}</small>
        )}
      </AccordionTrigger>
      <AccordionContent>{children}</AccordionContent>
    </AccordionItem>
  );
}

export function ChatInspector({
  open,
  isMobile,
  conversation,
  onClose,
}: {
  open: boolean;
  isMobile: boolean;
  conversation?: Conversation;
  onClose: () => void;
}) {
  const [expanded, setExpanded] = useState<string[]>(["context"]);
  const [backgroundOpen, setBackgroundOpen] = useState(false);
  const runs = useQuery({
    queryKey: ["background-runs"],
    queryFn: ({ signal }) =>
      request<{ items: BackgroundRun[] }>("/api/background-runs", { signal }),
    enabled: open,
    refetchInterval: open ? 5000 : false,
    refetchIntervalInBackground: false,
  });
  const connectors = useQuery({
    queryKey: ["mcp", "status"],
    queryFn: ({ signal }) =>
      request<Connector[]>("/api/mcp/status", { signal }),
    enabled: open,
    refetchInterval: open ? 10000 : false,
    refetchIntervalInBackground: false,
  });
  const active =
    runs.data?.items.filter((run) => activeStates.has(run.state)) ?? [];
  const sessions = new Set(
    active.flatMap((run) => (run.sessionId ? [run.sessionId] : [])),
  ).size;
  const connected = connectors.data?.filter(
    (item) => item.status.kind === "connected",
  ).length;
  const content = (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{ "aria-label": "Runtime status sections" }}
    >
      <DinoStatusCard conversation={conversation} enabled={open} />
      <div className="runtime-status-stacks">
        <Accordion multiple value={expanded} onValueChange={setExpanded}>
          <Stack id="context" title="Context">
            <ContextWindow
              conversation={conversation}
              enabled={open && expanded.includes("context")}
            />
          </Stack>
          <Stack
            id="tasks"
            title="Running tasks"
            summary={
              runs.data
                ? `${active.length} tasks · ${sessions} sessions`
                : undefined
            }
          >
            <AsyncContent
              pending={runs.isPending}
              error={runs.error}
              retry={runs.refetch}
            >
              {!active.length && (
                <p className="runtime-note">No active tasks or sessions.</p>
              )}
              {active.map((run) => (
                <button
                  className="runtime-task"
                  key={run.id}
                  onClick={() => setBackgroundOpen(true)}
                >
                  <span className="runtime-task-name">
                    {run.title || "Background task"}
                  </span>
                  <span>{run.state.replaceAll("_", " ")}</span>
                </button>
              ))}
            </AsyncContent>
            <Button
              size="xs"
              variant="ghost"
              onClick={() => setBackgroundOpen(true)}
            >
              View all tasks and sessions
            </Button>
          </Stack>
          <Stack
            id="connectors"
            title="Connectors"
            summary={
              connected === undefined ? undefined : `${connected} connected`
            }
          >
            <AsyncContent
              pending={connectors.isPending}
              error={connectors.error}
              retry={connectors.refetch}
            >
              {!connectors.data?.length && (
                <p className="runtime-note">No MCP connectors configured.</p>
              )}
              {connectors.data?.map((item) => (
                <div className="runtime-connector" key={item.name}>
                  <span
                    className={`runtime-dot ${item.status.kind}`}
                    aria-hidden="true"
                  />
                  <span>
                    {item.name}
                    <small>{item.tool_count} tools</small>
                  </span>
                  <span title={item.status.message}>
                    {item.status.kind === "error"
                      ? "Unavailable"
                      : item.status.kind === "connected"
                        ? "Connected"
                        : "Connecting…"}
                  </span>
                </div>
              ))}
            </AsyncContent>
          </Stack>
          <Stack id="activity" title="Activity Monitor">
            <HostActivity open={open && expanded.includes("activity")} />
          </Stack>
        </Accordion>
      </div>
    </ScrollArea>
  );
  const dialog = backgroundOpen && (
    <BackgroundWorkDialog onClose={() => setBackgroundOpen(false)} />
  );
  if (isMobile)
    return (
      <>
        <Sheet
          open={open}
          onOpenChange={(value) => {
            if (!value) onClose();
          }}
        >
          <SheetContent
            id="chat-runtime-status"
            showCloseButton={false}
            size="sm"
          >
            <div className="flex h-full min-h-0 flex-col gap-2">
              <div className="flex items-center justify-between">
                <SheetTitle>Runtime status</SheetTitle>
                <Button
                  variant="ghost"
                  size="icon-xs"
                  aria-label="Close runtime status"
                  onClick={onClose}
                >
                  <QuietIcon name="close" />
                </Button>
              </div>
              {content}
            </div>
          </SheetContent>
        </Sheet>
        {dialog}
      </>
    );
  return (
    <>
      {open && (
        <aside
          id="chat-runtime-status"
          aria-label="Runtime status"
          className="runtime-status"
        >
          {content}
        </aside>
      )}
      {dialog}
    </>
  );
}
