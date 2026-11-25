import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Star } from "lucide-react";
import { Button } from "@/components/ui/button";
import { QuietIcon } from "@/components/QuietIcon";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import { agentKeys, agentsApi, type Agent } from "@/features/agents/api";
import { chatKeys, type Conversation } from "@/features/chat/api";
import { MascotAvatar } from "@/features/chat/MascotAvatar";
import { dinoStatus } from "@/features/chat/dinoStatus";
import { teamActivityApi } from "@/features/team-activity/api";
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
  return raw.replace(/\s+/g, " ").trim();
}

export function HomeBotsSidebar({
  activeAgentId,
  pendingCount,
  onNavigate,
  onSearch,
}: {
  activeAgentId?: string;
  pendingCount: number;
  onNavigate: () => void;
  onSearch: () => void;
}) {
  const agentsQuery = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
    refetchInterval: 5000,
    retry: 1,
  });
  const activityQuery = useQuery({
    queryKey: ["team-activity", "sidebar-previews"],
    queryFn: ({ signal }) => teamActivityApi.list("", "", null, null, signal),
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
      if (msg.from_agent && msg.from_agent !== "operator" && msg.from_agent !== "main" && !snippets.has(msg.from_agent)) {
        snippets.set(msg.from_agent, text);
      }
      if (msg.to_agent && msg.to_agent !== "operator" && msg.to_agent !== "main" && !snippets.has(msg.to_agent)) {
        snippets.set(msg.to_agent, text);
      }
    }
    return snippets;
  }, [activityQuery.data?.items]);

  const mainStatus = dinoStatus(mainConversation.data?.activeRun, 0);
  const mainActive = !activeAgentId || activeAgentId === "main";

  return (
    <div className="home-bots-shell" aria-label="Home bots workspace">
      <div className="home-bots-topbar">
        <span className="home-bots-title">Bots</span>
        <div className="home-bots-actions">
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            aria-label="Search bots and workspace"
            onClick={onSearch}
          >
            <QuietIcon name="search" size={16} />
          </Button>
          <Button
            variant="ghost"
            size="icon-sm"
            nativeButton={false}
            aria-label="Browse starter bots and agents"
            render={<Link to="/agents" onClick={onNavigate} />}
          >
            <QuietIcon name="plus" size={16} />
          </Button>
        </div>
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
          <MascotAvatar size={60} />
          <span className="home-dino-star" aria-hidden="true">
            <Star size={11} strokeWidth={2.2} fill="currentColor" />
          </span>
        </span>
        <span className="home-dino-name">Dino</span>
        <span className="home-dino-sub">
          Main · {mainStatus.label}
        </span>
      </Link>

      <div className="home-bots-section-label">Teammates</div>
      {teammates.length > 0 ? (
        <nav className="home-bots-list" aria-label="Teammate bots">
          {teammates.map((agent) => {
            const active = activeAgentId === agent.id;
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
                onClick={onNavigate}
              >
                <span className="home-bot-avatar-wrap">
                  <AgentAvatar id={agent.id} name={agent.name} size={36} />
                  <span
                    className="home-bot-mood-dot"
                    data-mood={agent.mood ?? "idle"}
                    aria-hidden="true"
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
                  <span className="home-bot-preview">
                    {preview || "Ready for messages"}
                  </span>
                </span>
              </Link>
            );
          })}
        </nav>
      ) : (
        <div className="home-bots-empty">
          <p>Main starts alone. Add specialist bots from the catalog or enable a Space.</p>
          <Button
            size="sm"
            variant="outline"
            nativeButton={false}
            render={<Link to="/agents" onClick={onNavigate} />}
          >
            Browse starter bots
          </Button>
        </div>
      )}

      <div className="home-bots-footer" aria-label="Workspace shortcuts">
        <Link
          to="/agents"
          className="home-bots-footer-link"
          onClick={onNavigate}
        >
          <QuietIcon name="agents" size={12} />
          <span>Catalog</span>
        </Link>
        <Link
          to="/learning"
          className="home-bots-footer-link"
          onClick={onNavigate}
        >
          <QuietIcon name="learning" size={12} />
          <span>Learning</span>
          {pendingCount > 0 ? (
            <span className="home-bots-footer-count">{pendingCount}</span>
          ) : null}
        </Link>
        <Link
          to="/brain"
          className="home-bots-footer-link"
          onClick={onNavigate}
        >
          <QuietIcon name="brain" size={12} />
          <span>Brain</span>
        </Link>
      </div>
    </div>
  );
}
