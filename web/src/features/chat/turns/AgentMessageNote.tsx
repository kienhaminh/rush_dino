import { Fragment, useState } from "react";
import { Link } from "react-router-dom";
import type { Agent } from "@/features/agents/api";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import type { TeamMessage } from "@/features/team-activity/api";
import { clockTime } from "./timeLabels";

const VISIBLE_BOTS = 3;

function botName(id: string, agents: Map<string, Agent>): string {
  return id === "main" ? "Dino" : agents.get(id)?.name || id;
}

function botHref(id: string): string {
  return id === "main" ? "/chat" : `/chat/${encodeURIComponent(id)}`;
}

export function AgentMessageNote({
  targetAgentIds,
  items,
  agents,
  prefix = "Messaged",
  createdAt,
}: {
  targetAgentIds: string[];
  items: TeamMessage[];
  agents: Map<string, Agent>;
  prefix?: string;
  createdAt?: string;
}) {
  const [expanded, setExpanded] = useState(false);
  const shown = targetAgentIds.slice(0, VISIBLE_BOTS);
  const hidden = targetAgentIds.length - shown.length;
  const time = clockTime(createdAt ?? items[0]?.created_at ?? "");

  return (
    <div className="my-1 flex flex-col items-center gap-1.5">
      <div className="flex flex-wrap items-center justify-center gap-1 text-xs text-muted-foreground">
        <span>{prefix}</span>
        {shown.map((id, index) => {
          const role = id === "main" ? "Main" : agents.get(id)?.teamRole;
          return (
            <Fragment key={id}>
              {index > 0 ? (
                index === shown.length - 1 && hidden === 0 ? (
                  <span>and</span>
                ) : (
                  <span className="-ml-1">,</span>
                )
              ) : null}
              <Link
                to={botHref(id)}
                className="inline-flex h-[22px] items-center gap-1.5 rounded-full pr-1.5 pl-0.75 font-medium transition-colors hover:bg-muted hover:text-foreground"
              >
                <AgentAvatar
                  id={id}
                  avatar={agents.get(id)?.avatar}
                  size={16}
                />
                <span>
                  {botName(id, agents)}
                  {role ? ` · ${role}` : ""}
                </span>
              </Link>
            </Fragment>
          );
        })}
        {hidden > 0 || items.length > 0 ? (
          <button
            type="button"
            className="inline-flex cursor-pointer items-center gap-1 rounded-full px-1.5 py-0.5 transition-colors hover:text-foreground focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
            aria-expanded={expanded}
            aria-label={expanded ? "Hide messages" : "Show messages"}
            onClick={() => setExpanded((current) => !current)}
          >
            {hidden > 0 ? <span>+{hidden}</span> : null}
            {time ? <span>· {time}</span> : null}
          </button>
        ) : time ? (
          <span>· {time}</span>
        ) : null}
      </div>
      {expanded ? (
        <div className="w-full max-w-lg rounded-xl bg-item px-3 py-2 text-sm text-foreground">
          <div className="flex flex-col gap-2">
            {items.map((item) => {
              const target =
                item.to_agent === "main" ||
                targetAgentIds.includes(item.to_agent)
                  ? item.to_agent
                  : item.from_agent;
              const fromLabel = botName(item.from_agent, agents);
              const toLabel = botName(item.to_agent, agents);
              return (
                <div key={item.id} className="flex flex-col gap-1">
                  <div className="flex items-center justify-between gap-2 text-muted-foreground">
                    <span>
                      {fromLabel} → {toLabel}
                      {item.created_at
                        ? ` · ${clockTime(item.created_at)}`
                        : ""}
                    </span>
                    <Link
                      className="underline hover:text-foreground"
                      to={botHref(target)}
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
