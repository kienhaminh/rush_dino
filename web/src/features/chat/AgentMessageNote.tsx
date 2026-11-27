import { useState } from "react";
import { Link } from "react-router-dom";
import type { Agent } from "@/features/agents/api";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import type { TeamMessage } from "@/features/team-activity/api";

function formatShortTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "";
  return date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

export function AgentMessageNote({
  targetAgentIds,
  items,
  agents,
  prefix = "Messaged",
}: {
  targetAgentIds: string[];
  items: TeamMessage[];
  agents: Map<string, Agent>;
  prefix?: string;
}) {
  const [expanded, setExpanded] = useState(false);

  const firstTarget = targetAgentIds[0];
  const label =
    targetAgentIds.length === 1 && firstTarget
      ? agents.get(firstTarget)?.name || firstTarget
      : `${targetAgentIds.length} agents`;

  return (
    <div className="my-1 flex flex-col items-center gap-1.5">
      <button
        type="button"
        className="inline-flex cursor-pointer items-center gap-1.5 rounded-full px-2 py-0.5 text-xs text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
        aria-expanded={expanded}
        onClick={() => setExpanded((current) => !current)}
      >
        <span>{prefix}</span>
        <span
          className="inline-flex items-center -space-x-1.5"
          aria-hidden="true"
        >
          {targetAgentIds.slice(0, 4).map((id) => (
            <span
              key={id}
              className="inline-flex rounded-full ring-2 ring-background"
            >
              <AgentAvatar id={id} avatar={agents.get(id)?.avatar} size={18} />
            </span>
          ))}
        </span>
        <span> {label}</span>
      </button>
      {expanded ? (
        <div className="direct-handoff-card w-full max-w-lg">
          <div className="flex flex-col gap-2">
            {items.map((item) => {
              const target =
                item.to_agent === "main" ||
                targetAgentIds.includes(item.to_agent)
                  ? item.to_agent
                  : item.from_agent;
              const fromLabel =
                item.from_agent === "main"
                  ? "Dino"
                  : agents.get(item.from_agent)?.name || item.from_agent;
              const toLabel =
                item.to_agent === "main"
                  ? "Dino"
                  : agents.get(item.to_agent)?.name || item.to_agent;
              return (
                <div key={item.id} className="flex flex-col gap-1">
                  <div className="flex items-center justify-between gap-2 text-muted-foreground">
                    <span>
                      {fromLabel} → {toLabel}
                      {item.created_at
                        ? ` · ${formatShortTime(item.created_at)}`
                        : ""}
                    </span>
                    <Link
                      className="underline hover:text-foreground"
                      to={
                        target === "main"
                          ? "/chat"
                          : `/chat/${encodeURIComponent(target)}`
                      }
                    >
                      Open {target === "main" ? "Dino" : toLabel}
                    </Link>
                  </div>
                  <p className="line-clamp-3 whitespace-pre-wrap break-words">
                    {item.content}
                  </p>
                </div>
              );
            })}
          </div>
        </div>
      ) : null}
    </div>
  );
}
