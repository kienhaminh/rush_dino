import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Button } from "@/components/ui/button";
import { StatusDot } from "@/components/ui/status-dot";
import { QuietIcon } from "@/components/QuietIcon";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import { AgentEditor } from "@/features/agents/AgentEditor";
import { agentKeys, agentsApi, type Agent } from "@/features/agents/api";
import { chatKeys, type Conversation } from "@/features/chat/api";
import { MascotAvatar } from "@/components/conversation/MascotAvatar";
import { dinoStatus } from "@/lib/dinoStatus";
import { teamActivityApi } from "@/features/team-activity/api";
import { attentionApi, attentionKeys } from "@/lib/attentionApi";

function byAgentOrder(a: Agent, b: Agent) {
  const aSpace = a.spaceOwner ? 1 : 0;
  const bSpace = b.spaceOwner ? 1 : 0;
  if (aSpace !== bSpace) return aSpace - bSpace;
  return a.name.localeCompare(b.name, undefined, {
    numeric: true,
    sensitivity: "base",
  });
}

function compactPreview(raw: string): string {
  return raw
    .replace(/\s+/g, " ")
    .trim()
    .replace(/^[-*#>\s]+/, "");
}

export function HomeBotsSidebar({
  activeAgentId,
  onNavigate,
  onSearch,
}: {
  activeAgentId?: string;
  onNavigate: () => void;
  onSearch: () => void;
}) {
  const [creating, setCreating] = useState(false);
  const attentionQuery = useQuery({
    queryKey: attentionKeys.all,
    queryFn: ({ signal }) => attentionApi.get(signal),
    refetchInterval: 5000,
    retry: 1,
  });
  const agentsQuery = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
    refetchInterval: 5000,
    retry: 1,
  });
  const activityQuery = useQuery({
    queryKey: ["team-activity", "sidebar-previews"],
    queryFn: ({ signal }) =>
      teamActivityApi.list("", "", null, null, signal, { limit: 100 }),
    refetchInterval: 10000,
    retry: false,
  });
  const mainConversation = useQuery<Conversation | undefined>({
    queryKey: chatKeys.conversation,
    queryFn: async () => undefined,
    enabled: false,
  });

  const teammates = useMemo(() => {
    const items = agentsQuery.data?.items ?? [];
    return items.filter((agent) => agent.id !== "main").sort(byAgentOrder);
  }, [agentsQuery.data?.items]);

  const latestByAgent = useMemo(() => {
    const snippets = new Map<string, string>();
    for (const msg of activityQuery.data?.items ?? []) {
      const text = compactPreview(msg.content);
      if (!text) continue;
      if (
        msg.from_agent &&
        msg.from_agent !== "operator" &&
        msg.from_agent !== "main" &&
        !snippets.has(msg.from_agent)
      ) {
        snippets.set(msg.from_agent, text);
      }
      if (
        msg.to_agent &&
        msg.to_agent !== "operator" &&
        msg.to_agent !== "main" &&
        !snippets.has(msg.to_agent)
      ) {
        snippets.set(msg.to_agent, text);
      }
    }
    return snippets;
  }, [activityQuery.data?.items]);

  const liveActiveTeammates = useMemo(
    () =>
      teammates.filter((agent) => agent.mood && agent.mood !== "idle").length,
    [teammates],
  );
  const mainStatus = dinoStatus(
    mainConversation.data?.activeRun,
    liveActiveTeammates,
  );
  const mainActive = !activeAgentId || activeAgentId === "main";
  const waiting = Boolean(attentionQuery.data?.items?.length);

  return (
    <div
      className="flex min-h-0 flex-1 flex-col gap-1 px-2 pt-1 pb-2"
      aria-label="Home bots workspace"
    >
      <div className="flex min-h-7 items-center justify-end gap-0.5">
        <h2 className="sr-only">Bots</h2>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          aria-label="Search bots and workspace"
          title="Search (⌘K)"
          onClick={onSearch}
        >
          <QuietIcon name="search" size={16} />
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          aria-label="New bot"
          title="New bot"
          onClick={() => setCreating(true)}
        >
          <QuietIcon name="plus" size={16} />
        </Button>
      </div>

      <Link
        to="/chat"
        className="group mb-2 flex flex-col items-center gap-1 rounded-lg p-2 text-center text-foreground no-underline transition-colors duration-150 ease-out hover:bg-muted"
        aria-label={
          waiting ? "Dino · Main bot · Waiting on you" : "Dino · Main bot"
        }
        aria-current={mainActive ? "page" : undefined}
        onClick={onNavigate}
      >
        <span className="relative grid size-14 place-items-center">
          <MascotAvatar size={56} />
          {waiting || mainStatus.tone !== "idle" ? (
            <span className="absolute right-0 bottom-0 flex rounded-full bg-background p-0.5 group-hover:bg-muted">
              <StatusDot
                status={
                  waiting || mainStatus.tone === "waiting"
                    ? "waiting"
                    : "running"
                }
                title={waiting ? "Waiting on you" : mainStatus.label}
              />
            </span>
          ) : null}
        </span>
        <span className="text-base font-medium leading-5">Dino</span>
        <span className="text-sm text-subtle-foreground">
          Main · {mainStatus.label}
        </span>
      </Link>

      {teammates.length > 0 ? (
        <nav className="flex flex-col gap-0.5" aria-label="Peer bots">
          {teammates.map((agent) => {
            const active = activeAgentId === agent.id;
            const needsYou = (agent.pendingApprovalCount ?? 0) > 0;
            const preview =
              agent.activeTask ||
              latestByAgent.get(agent.id) ||
              agent.owns ||
              agent.description;
            return (
              <Link
                key={agent.id}
                to={`/chat/${encodeURIComponent(agent.id)}`}
                className="flex min-w-0 items-center gap-3 rounded-lg p-2 text-foreground no-underline transition-colors duration-150 ease-out hover:bg-muted data-[active=true]:bg-sidebar-accent"
                data-active={active || undefined}
                aria-current={active ? "page" : undefined}
                title={
                  agent.activeTask ||
                  `Status: ${(agent.mood ?? "idle").replaceAll("_", " ")}`
                }
                onClick={onNavigate}
              >
                <span className="relative flex-none">
                  <AgentAvatar
                    id={agent.id}
                    name={agent.name}
                    avatar={agent.avatar}
                    mood={agent.mood}
                    pendingApprovalCount={agent.pendingApprovalCount}
                    lastCompletedAt={agent.lastCompletedAt}
                    size={36}
                  />
                </span>
                <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                  <span className="flex min-w-0 items-baseline gap-1">
                    <span className="truncate text-base font-medium leading-5">
                      {agent.name}
                    </span>
                    {agent.spaceOwner ? (
                      <span className="ml-auto flex-none font-mono text-xs text-subtle-foreground">
                        {agent.spaceOwner}
                      </span>
                    ) : null}
                  </span>
                  <span
                    className="truncate text-sm text-muted-foreground data-[attention=true]:text-foreground"
                    data-attention={needsYou || undefined}
                  >
                    {needsYou
                      ? "Waiting on your approval"
                      : preview || "Ready for messages"}
                  </span>
                </span>
                {needsYou ? (
                  <StatusDot
                    status="waiting"
                    title="Waiting on your approval"
                  />
                ) : (agent.pendingInboxCount ?? 0) > 0 ? (
                  <span
                    className="min-w-4.5 flex-none text-right font-mono text-xs tabular-nums text-subtle-foreground"
                    title={`${agent.pendingInboxCount} queued`}
                  >
                    {agent.pendingInboxCount}
                  </span>
                ) : null}
              </Link>
            );
          })}
        </nav>
      ) : null}
      {creating ? (
        <AgentEditor
          onClose={() => {
            setCreating(false);
            onNavigate();
          }}
        />
      ) : null}
    </div>
  );
}
