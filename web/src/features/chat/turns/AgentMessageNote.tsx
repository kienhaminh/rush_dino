import { Fragment } from "react";
import { Link } from "react-router-dom";
import type { Agent } from "@/features/agents/api";
import { AgentAvatar } from "@/features/agents/AgentAvatar";

const VISIBLE_BOTS = 3;

function botName(id: string, agents: Map<string, Agent>): string {
  return id === "main" ? "Dino" : agents.get(id)?.name || id;
}

function botHref(id: string): string {
  return id === "main" ? "/chat" : `/chat/${encodeURIComponent(id)}`;
}

export function AgentMessageNote({
  targetAgentIds,
  agents,
  prefix = "Messaged",
}: {
  targetAgentIds: string[];
  agents: Map<string, Agent>;
  prefix?: string;
}) {
  const shown = targetAgentIds.slice(0, VISIBLE_BOTS);
  const hidden = targetAgentIds.length - shown.length;
  const compact = targetAgentIds.length >= VISIBLE_BOTS;

  return (
    <div className="my-1 flex flex-col items-center">
      <div className="flex flex-wrap items-center justify-center gap-1 text-xs text-muted-foreground">
        <span>{prefix}</span>
        {compact ? (
          <span className="inline-flex items-center -space-x-1">
            {shown.map((id) => {
              const role = id === "main" ? "Main" : agents.get(id)?.teamRole;
              const label = `${botName(id, agents)}${role ? ` · ${role}` : ""}`;
              return (
                <Link
                  key={id}
                  to={botHref(id)}
                  aria-label={label}
                  title={label}
                  className="inline-flex size-[22px] items-center justify-center rounded-full bg-background ring-1 ring-background transition-transform hover:z-10 hover:scale-110 focus-visible:z-10 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
                >
                  <AgentAvatar
                    id={id}
                    avatar={agents.get(id)?.avatar}
                    size={18}
                  />
                </Link>
              );
            })}
          </span>
        ) : (
          shown.map((id, index) => {
            const role = id === "main" ? "Main" : agents.get(id)?.teamRole;
            return (
              <Fragment key={id}>
                {index > 0 ? <span>and</span> : null}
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
          })
        )}
        {hidden > 0 ? <span>+{hidden}</span> : null}
      </div>
    </div>
  );
}
