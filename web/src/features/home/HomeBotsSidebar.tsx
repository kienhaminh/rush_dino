import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Bell } from "lucide-react";
import { Button } from "@/components/ui/button";
import { StatusDot } from "@/components/ui/status-dot";
import { QuietIcon } from "@/components/QuietIcon";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import { AgentEditor } from "@/features/agents/AgentEditor";
import { agentKeys, agentsApi, type Agent } from "@/features/agents/api";
import { chatKeys, type Conversation } from "@/features/chat/api";
import { MascotAvatar } from "@/features/chat/MascotAvatar";
import { dinoStatus } from "@/features/chat/dinoStatus";
import { teamActivityApi } from "@/features/team-activity/api";
import { AttentionDialog } from "./AttentionDialog";
import { attentionApi, attentionKeys } from "./attentionApi";
import "./HomeBotsSidebar.css";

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
  const [attentionOpen, setAttentionOpen] = useState(false);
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
  const attentionTotal = attentionQuery.data?.summary?.total ?? 0;

  return (
    <div className="home-bots-shell" aria-label="Home bots workspace">
      <div className="home-bots-topbar">
        <h2 className="sr-only">Bots</h2>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          className="relative"
          aria-label={
            attentionTotal > 0
              ? `Attention, ${attentionTotal} items`
              : "Attention"
          }
          title="Attention"
          onClick={() => setAttentionOpen(true)}
        >
          <Bell />
          {attentionTotal > 0 ? (
            <span className="home-bots-count" aria-hidden="true">
              {attentionTotal}
            </span>
          ) : null}
        </Button>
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
        className="home-dino-hero"
        data-active={mainActive || undefined}
        aria-label="Dino · Main bot"
        aria-current={mainActive ? "page" : undefined}
        onClick={onNavigate}
      >
        <span className="home-dino-avatar">
          <MascotAvatar size={56} />
          {mainStatus.tone !== "idle" ? (
            <span className="home-status-dot">
              <StatusDot
                status={mainStatus.tone === "working" ? "running" : "waiting"}
              />
            </span>
          ) : null}
        </span>
        <span className="home-dino-name">Dino</span>
        <span className="home-dino-sub">Main · {mainStatus.label}</span>
      </Link>

      {teammates.length > 0 ? (
        <nav className="home-bots-list" aria-label="Peer bots">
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
                className="home-bot-row"
                data-active={active || undefined}
                aria-current={active ? "page" : undefined}
                title={
                  agent.activeTask ||
                  `Status: ${(agent.mood ?? "idle").replaceAll("_", " ")}`
                }
                onClick={onNavigate}
              >
                <span className="home-bot-avatar-wrap">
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
                <span className="home-bot-meta">
                  <span className="home-bot-name-row">
                    <span className="home-bot-name">{agent.name}</span>
                    {agent.spaceOwner ? (
                      <span className="home-bot-space-tag">
                        {agent.spaceOwner}
                      </span>
                    ) : null}
                  </span>
                  <span
                    className="home-bot-preview"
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
                    className="home-bot-inbox-count"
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
      {attentionOpen ? (
        <AttentionDialog
          data={attentionQuery.data}
          isPending={attentionQuery.isPending}
          error={attentionQuery.error}
          onClose={() => setAttentionOpen(false)}
          onNavigate={onNavigate}
        />
      ) : null}
    </div>
  );
}
