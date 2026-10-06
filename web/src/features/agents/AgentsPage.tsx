import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { ChevronRight, Plus } from "lucide-react";
import { AsyncContent, EmptyState } from "../../components/AsyncContent";
import { PageHeading } from "../../components/PageHeading";
import { agentsApi, agentKeys } from "./api";
import { AgentEditor } from "./AgentEditor";

export function AgentsPage() {
  const [creating, setCreating] = useState(false);
  const [filter, setFilter] = useState("");
  const query = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
  });
  const agents =
    query.data?.items.filter((a) =>
      `${a.name} ${a.description}`.toLowerCase().includes(filter.toLowerCase()),
    ) ?? [];
  return (
    <div className="page">
      <PageHeading
        title="Agents"
        subtitle="Your persistent team. Inspect instructions, tools and skills."
      >
        <button className="primary" onClick={() => setCreating(true)}>
          <Plus size={16} />
          New agent
        </button>
      </PageHeading>
      <input
        className="filter-input"
        aria-label="Filter agents"
        placeholder="Find an agent…"
        value={filter}
        onChange={(event) => setFilter(event.target.value)}
      />
      <AsyncContent
        pending={query.isPending}
        error={query.error}
        retry={query.refetch}
      >
        {agents.length ? (
          <div className="resource-list">
            {agents.map((agent) => (
              <Link
                className="resource-row"
                key={agent.id}
                to={`/agents/${encodeURIComponent(agent.id)}`}
              >
                <span className="resource-icon emoji">{agent.emoji}</span>
                <div className="resource-description">
                  <strong>{agent.name}</strong>
                  <p>{agent.description}</p>
                </div>
                <span className="muted">
                  {agent.projectName ?? agent.resolvedModel ?? agent.modelTier}
                </span>
                <ChevronRight size={16} />
              </Link>
            ))}
          </div>
        ) : (
          <EmptyState
            title={filter ? "No matching agents" : "Build your team"}
            description={
              filter
                ? "Try another name or description."
                : "Create an agent with its own instructions and model tier."
            }
          />
        )}
      </AsyncContent>
      {creating ? <AgentEditor onClose={() => setCreating(false)} /> : null}
    </div>
  );
}
