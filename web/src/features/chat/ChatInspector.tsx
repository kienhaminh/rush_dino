import { useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import {
  Accordion,
  AccordionItem,
  AccordionTrigger,
  AccordionContent,
} from "@/components/ui/accordion";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { ScrollArea } from "@/components/ui/scroll-area";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { StatusDot, type StatusDotStatus } from "@/components/ui/status-dot";
import { QuietIcon } from "@/components/QuietIcon";
import { AsyncContent } from "@/components/AsyncContent";
import { request } from "@/lib/http";
import { agentKeys, agentsApi } from "@/features/agents/api";
import { AgentEditor } from "@/features/agents/AgentEditor";
import { AgentLoopsPanel } from "@/features/agents/AgentLoopsPanel";
import { AgentMoodBadge } from "@/features/agents/AgentMoodBadge";
import { spaceKeys, spacesApi } from "@/features/spaces/api";
import { HostActivity, type HostMetrics } from "./HostActivity";
import { ContextWindow } from "./ContextWindow";
import { DinoStatusCard } from "./DinoStatusCard";
import { BotModelSettings } from "./BotModelSettings";
import { PanelField, PanelSection } from "./PanelSection";
import { BackgroundWorkDialog } from "../background-work/BackgroundWorkDialog";
import type { Conversation } from "./api";
import { useDeveloperMode } from "../settings/developerMode";
import "./runtime-panel.css";

type Connector = {
  name: string;
  status: { kind: "connecting" | "connected" | "error"; message?: string };
  tool_count: number;
};
/** How a background run reads as a status dot: amber only when it waits on
 * the operator. */
function runStatus(state: string): StatusDotStatus {
  if (["awaiting_approval", "awaiting_input", "blocked"].includes(state))
    return "waiting";
  if (state === "failed") return "failed";
  return "running";
}

const connectorStatus: Record<Connector["status"]["kind"], StatusDotStatus> = {
  connecting: "running",
  connected: "done",
  error: "failed",
};

type BackgroundRun = {
  id: string;
  title: string;
  state: string;
  sessionId: string | null;
};
type SystemCapabilities = {
  localClis?: { id: string; label: string; installed: boolean }[];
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

export function ChatInspector({
  open,
  isMobile,
  conversation,
  liveTeammates = 0,
  onClose,
}: {
  open: boolean;
  isMobile: boolean;
  conversation?: Conversation;
  liveTeammates?: number;
  onClose: () => void;
}) {
  const [tab, setTab] = useState<"activity" | "contract" | "routines">(
    "activity",
  );
  const [expanded, setExpanded] = useState<string[]>([]);
  const [backgroundOpen, setBackgroundOpen] = useState(false);
  const [editingMain, setEditingMain] = useState(false);
  const developerMode = useDeveloperMode();
  const activityOpen =
    developerMode &&
    open &&
    tab === "activity" &&
    expanded.includes("activity");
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
  const runs = useQuery({
    queryKey: ["background-runs"],
    queryFn: ({ signal }) =>
      request<{ items: BackgroundRun[] }>("/api/background-runs", { signal }),
    enabled: open && tab === "activity",
    refetchInterval: open ? 5000 : false,
    refetchIntervalInBackground: false,
  });
  const connectors = useQuery({
    queryKey: ["mcp", "status"],
    queryFn: ({ signal }) =>
      request<Connector[]>("/api/mcp/status", { signal }),
    enabled: open && tab === "activity",
    refetchInterval: open ? 10000 : false,
    refetchIntervalInBackground: false,
  });
  const capabilities = useQuery({
    queryKey: ["system", "capabilities"],
    queryFn: ({ signal }) =>
      request<SystemCapabilities>("/api/system/capabilities", { signal }),
    enabled: open,
    staleTime: 60000,
    retry: false,
  });
  const agents = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
    enabled: open && tab === "contract",
    retry: false,
  });
  const mainBot = useQuery({
    queryKey: agentKeys.main,
    queryFn: ({ signal }) => agentsApi.getMain(signal),
    enabled: open,
    retry: false,
  });
  const spaces = useQuery({
    queryKey: spaceKeys.all,
    queryFn: ({ signal }) => spacesApi.list(signal),
    enabled: open && tab === "contract",
    retry: false,
  });

  const active =
    runs.data?.items?.filter((run) => activeStates.has(run.state)) ?? [];
  const sessions = new Set(
    active.flatMap((run) => (run.sessionId ? [run.sessionId] : [])),
  ).size;
  const connected = connectors.data?.filter(
    (item) => item.status.kind === "connected",
  ).length;
  const installedClis =
    capabilities.data?.localClis?.filter((cli) => cli.installed) ?? [];

  const enabledSpaces = (spaces.data ?? []).filter((space) => space.enabled);
  const peers = (agents.data?.items ?? []).filter((a) => a.id !== "main");
  const content = (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{ "aria-label": "Runtime status sections" }}
    >
      <div className="panel-stack">
        <DinoStatusCard
          conversation={conversation}
          enabled={open}
          liveTeammates={liveTeammates}
        />
        {mainBot.data ? (
          <BotModelSettings
            bot={mainBot.data}
            disabled={Boolean(conversation?.activeRun)}
            disabledReason="Finish current turn to change model or effort"
          />
        ) : null}
        <ToggleGroup
          variant="segmented"
          size="sm"
          className="self-center"
          value={[tab]}
          aria-label="Main bot panel view"
          onValueChange={(values) => {
            const next = values[0];
            if (
              next === "activity" ||
              next === "contract" ||
              next === "routines"
            ) {
              setTab(next);
            }
          }}
        >
          <ToggleGroupItem value="activity">Activity</ToggleGroupItem>
          <ToggleGroupItem value="contract">Contract</ToggleGroupItem>
          <ToggleGroupItem value="routines">Routines</ToggleGroupItem>
        </ToggleGroup>

        {tab === "activity" ? (
          <>
            <PanelSection
              title="Running tasks"
              summary={
                runs.data
                  ? `${active.length} tasks · ${sessions} sessions`
                  : undefined
              }
            >
              <div className="panel-box">
                <AsyncContent
                  pending={runs.isPending}
                  error={runs.error}
                  retry={runs.refetch}
                >
                  {!active.length && (
                    <p className="panel-note">No active tasks or sessions.</p>
                  )}
                  {active.map((run) => (
                    <button
                      type="button"
                      className="panel-row"
                      key={run.id}
                      onClick={() => setBackgroundOpen(true)}
                    >
                      <StatusDot status={runStatus(run.state)} />
                      <span className="panel-row-text">
                        <span>{run.title || "Background task"}</span>
                        <span>{run.state.replaceAll("_", " ")}</span>
                      </span>
                    </button>
                  ))}
                </AsyncContent>
                <button
                  type="button"
                  className="panel-more"
                  onClick={() => setBackgroundOpen(true)}
                >
                  View all tasks and sessions
                </button>
              </div>
            </PanelSection>
            <PanelSection
              title="Connectors"
              summary={
                connected === undefined ? undefined : `${connected} connected`
              }
            >
              <div className="panel-box">
                <AsyncContent
                  pending={connectors.isPending}
                  error={connectors.error}
                  retry={connectors.refetch}
                >
                  {!connectors.data?.length && (
                    <p className="panel-note">No MCP connectors configured.</p>
                  )}
                  {connectors.data?.map((item) => (
                    <div className="panel-row" key={item.name}>
                      <StatusDot status={connectorStatus[item.status.kind]} />
                      <span className="panel-row-text">
                        <span>{item.name}</span>
                        <span>{item.tool_count} tools</span>
                      </span>
                      <span
                        className="text-sm text-muted-foreground"
                        title={item.status.message}
                      >
                        {item.status.kind === "error"
                          ? "Unavailable"
                          : item.status.kind === "connected"
                            ? "Connected"
                            : "Connecting…"}
                      </span>
                    </div>
                  ))}
                </AsyncContent>
              </div>
            </PanelSection>
            {installedClis.length > 0 && (
              <PanelSection
                title="Local CLIs"
                summary={`${installedClis.length} ready`}
              >
                <div className="panel-box">
                  <div className="panel-chips">
                    {installedClis.map((cli) => (
                      <Badge key={cli.id} variant="secondary">
                        {cli.id}
                      </Badge>
                    ))}
                  </div>
                </div>
              </PanelSection>
            )}
            {developerMode && (
              <PanelSection title="Developer">
                <Accordion
                  multiple
                  value={expanded}
                  onValueChange={setExpanded}
                >
                  <Stack
                    id="context"
                    title="Context"
                    summary={
                      <div
                        className="chat-context-summary"
                        data-visible={!expanded.includes("context")}
                        aria-hidden={expanded.includes("context")}
                      >
                        <ContextWindow
                          conversation={conversation}
                          enabled={open && !expanded.includes("context")}
                          compact
                        />
                      </div>
                    }
                  >
                    <ContextWindow
                      conversation={conversation}
                      enabled={open && expanded.includes("context")}
                    />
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
              </PanelSection>
            )}
          </>
        ) : tab === "contract" ? (
          <>
            <PanelSection title="Contract">
              <dl className="panel-box">
                {mainBot.data?.rules ? (
                  <PanelField label="Rules">
                    <span className="whitespace-pre-wrap">
                      {mainBot.data.rules}
                    </span>
                  </PanelField>
                ) : null}
                <PanelField label="Owns">
                  {mainBot.data?.owns ||
                    "Operator conversation, workspace routing, peer bot coordination, and final verified proof."}
                </PanelField>
                <PanelField label="Won't do">
                  {mainBot.data?.antiJobs ||
                    "Bypass approval boundaries or fabricate checks without running them."}
                </PanelField>
              </dl>
            </PanelSection>
            <PanelSection title="Active Spaces">
              <div className="panel-box">
                {enabledSpaces.length > 0 ? (
                  <div className="panel-chips">
                    {enabledSpaces.map((space) => (
                      <Badge key={space.id} variant="secondary">
                        {space.id}
                      </Badge>
                    ))}
                  </div>
                ) : (
                  <p className="panel-note">No Spaces enabled yet.</p>
                )}
              </div>
            </PanelSection>
            {peers.length > 0 ? (
              <PanelSection title="Peer bots">
                <div className="panel-box">
                  {peers.map((agent) => (
                    <Link
                      key={agent.id}
                      to={`/chat/${encodeURIComponent(agent.id)}`}
                      className="panel-row"
                    >
                      <span className="panel-row-text">
                        <span>{agent.name}</span>
                      </span>
                      <AgentMoodBadge mood={agent.mood} />
                    </Link>
                  ))}
                </div>
              </PanelSection>
            ) : null}
            <div className="panel-actions">
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={!mainBot.data}
                onClick={() => setEditingMain(true)}
              >
                Edit Dino
              </Button>
            </div>
          </>
        ) : (
          <AgentLoopsPanel
            agentId="main"
            agents={agents.data?.items ?? (mainBot.data ? [mainBot.data] : [])}
          />
        )}
      </div>
    </ScrollArea>
  );
  const dialog = backgroundOpen && (
    <BackgroundWorkDialog onClose={() => setBackgroundOpen(false)} />
  );
  const mainEditor =
    editingMain && mainBot.data ? (
      <AgentEditor agent={mainBot.data} onClose={() => setEditingMain(false)} />
    ) : null;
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
            className="data-[size=sm]:w-[min(328px,calc(100vw-1rem))]"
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
        {mainEditor}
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
      {mainEditor}
    </>
  );
}
