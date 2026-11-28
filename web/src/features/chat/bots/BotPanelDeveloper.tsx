import { useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  Accordion,
  AccordionItem,
  AccordionTrigger,
  AccordionContent,
} from "@/components/ui/accordion";
import { request } from "@/lib/http";
import { ContextWindow } from "../inspector/ContextWindow";
import { HostActivity, type HostMetrics } from "../inspector/HostActivity";
import { PanelSection } from "../inspector/PanelSection";
import type { Conversation } from "../api";

function Stack({
  id,
  title,
  summary,
  children,
}: {
  id: string;
  title: string;
  summary?: ReactNode;
  children: ReactNode;
}) {
  return (
    <AccordionItem className="mb-2 last:mb-0" value={id} variant="card">
      <AccordionTrigger aria-label={title}>
        <span className="shrink-0 whitespace-nowrap">{title}</span>
        {summary && <div data-slot="accordion-trigger-summary">{summary}</div>}
      </AccordionTrigger>
      <AccordionContent>{children}</AccordionContent>
    </AccordionItem>
  );
}

export function BotPanelDeveloper({
  conversation,
}: {
  conversation?: Conversation;
}) {
  const [expanded, setExpanded] = useState<string[]>([]);
  const contextOpen = expanded.includes("context");
  const activityOpen = expanded.includes("activity");
  const hostMetrics = useQuery({
    queryKey: ["system", "host-metrics"],
    queryFn: ({ signal }) =>
      request<HostMetrics>("/api/system/host-metrics", { signal }),
    enabled: activityOpen,
    refetchInterval: activityOpen ? 2000 : false,
    refetchIntervalInBackground: false,
    staleTime: 1000,
    retry: 1,
  });

  return (
    <PanelSection title="Developer">
      <div className="flex flex-col rounded-xl border border-border bg-card p-1">
        <Accordion multiple value={expanded} onValueChange={setExpanded}>
          <Stack
            id="context"
            title="Context"
            summary={
              <div
                className="chat-context-summary"
                data-visible={!contextOpen}
                aria-hidden={contextOpen}
              >
                <ContextWindow
                  conversation={conversation}
                  enabled={!contextOpen}
                  compact
                />
              </div>
            }
          >
            <ContextWindow conversation={conversation} enabled={contextOpen} />
          </Stack>
          <Stack
            id="activity"
            title="Activity Monitor"
            summary={
              activityOpen
                ? hostMetrics.isError
                  ? "Offline"
                  : hostMetrics.data
                    ? "Live · 2s"
                    : "Loading…"
                : undefined
            }
          >
            <HostActivity metrics={hostMetrics} />
          </Stack>
        </Accordion>
      </div>
    </PanelSection>
  );
}
