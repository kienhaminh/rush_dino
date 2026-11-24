import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { QuietIcon } from "@/components/QuietIcon";
import { AgentAvatar } from "./AgentAvatar";
import { AgentMoodBadge } from "./AgentMoodBadge";
import { AgentLoopsPanel } from "./AgentLoopsPanel";
import {
  Card,
  CardContent,
  CardTitle,
  CardDescription,
} from "@/components/ui/card";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import {
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
} from "@/components/ui/input-group";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "../../components/AsyncContent";
import { agentsApi, agentKeys, agentRoleTags, oversightLabel } from "./api";
import type { Agent } from "./api";
import { AgentEditor } from "./AgentEditor";
import "./agents.css";

function byName(a: Agent, b: Agent) {
  return a.name.localeCompare(b.name, undefined, {
    numeric: true,
    sensitivity: "base",
  });
}

function toolCount(agent: Agent): number | null {
  if (agent.tools == null) return null;
  return agent.tools
    .split(",")
    .map((tool) => tool.trim())
    .filter(Boolean).length;
}

function agentSummary(agents: Agent[]) {
  const pausedCount = agents.filter((agent) =>
    Boolean(agent.pausedReason),
  ).length;
  const activeCount = agents.filter(
    (agent) => agent.mood && agent.mood !== "idle" && agent.mood !== "blocked",
  ).length;
  const parts = [
    `${agents.length} ${agents.length === 1 ? "agent" : "agents"}`,
  ];
  if (activeCount) parts.push(`${activeCount} active`);
  if (pausedCount) parts.push(`${pausedCount} paused`);
  return parts.join(" · ");
}

function AgentCard({
  agent,
  onResume,
  resuming,
  busy,
}: {
  agent: Agent;
  onResume: (id: string) => void;
  resuming: boolean;
  busy: boolean;
}) {
  const isMain = agent.id === "main";
  const isPaused = Boolean(agent.pausedReason);
  const tools = toolCount(agent);
  const roleTags = agentRoleTags(agent);
  const pendingInbox = agent.pendingInboxCount ?? 0;
  const assignmentRole =
    !isMain && !roleTags.length
      ? agent.teamRole === "pm"
        ? "PM"
        : agent.teamRole === "specialist"
          ? "Specialist"
          : null
      : null;

  return (
    <Card className="h-full" size="sm">
      <Link
        className="agent-card-link px-(--card-spacing)"
        aria-label={`Open ${agent.name}`}
        to={`/agents/${encodeURIComponent(agent.id)}`}
      >
        <div className="agent-card-identity">
          <AgentAvatar id={agent.id} name={agent.name} />
          <CardTitle className="min-w-0 flex-1">
            <h2 className="truncate" title={agent.name}>
              {agent.name}
            </h2>
          </CardTitle>
          <AgentMoodBadge mood={agent.mood} title={agent.activeTask} />
        </div>
        <CardDescription>
          <span className="line-clamp-2">
            {agent.activeTask
              ? agent.activeTask
              : agent.owns ||
                agent.description ||
                "Open this agent to view its instructions and available tools."}
          </span>
        </CardDescription>
        <div className="agent-card-tags">
          {isMain ? <Badge variant="secondary">Main</Badge> : null}
          {agent.spaceOwner ? (
            <Badge variant="outline">Space: {agent.spaceOwner}</Badge>
          ) : null}
          {agent.oversight ? (
            <Badge variant="outline">{oversightLabel(agent.oversight)}</Badge>
          ) : null}
          {pendingInbox > 0 ? (
            <Badge variant="attention">{pendingInbox} queued</Badge>
          ) : null}
          {roleTags.map((tag) => (
            <Badge variant="secondary" key={tag}>
              {tag}
            </Badge>
          ))}
          {assignmentRole ? (
            <Badge variant="secondary">{assignmentRole}</Badge>
          ) : null}
          {tools !== null ? (
            <span className="agent-tool-count">
              {tools} {tools === 1 ? "tool" : "tools"}
            </span>
          ) : null}
        </div>
      </Link>
      {isPaused ? (
        <Button
          className="self-start"
          size="sm"
          type="button"
          variant="outline"
          disabled={busy}
          onClick={() => onResume(agent.id)}
        >
          {resuming ? "Resuming…" : "Resume"}
        </Button>
      ) : null}
    </Card>
  );
}

export function AgentsPage() {
  const [creating, setCreating] = useState(false);
  const [showCatalog, setShowCatalog] = useState(false);
  const [filter, setFilter] = useState("");
  const client = useQueryClient();
  const query = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
  });
  const catalogQuery = useQuery({
    queryKey: agentKeys.catalog,
    queryFn: ({ signal }) => agentsApi.catalog(signal),
  });
  const resume = useMutation({
    mutationFn: (id: string) => agentsApi.resume(id),
    onSuccess: () => client.invalidateQueries({ queryKey: agentKeys.all }),
  });
  const installStarter = useMutation({
    mutationFn: (id: string) => agentsApi.installStarter(id),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: agentKeys.all });
      await client.invalidateQueries({ queryKey: agentKeys.catalog });
    },
  });

  const allAgents = useMemo(
    () => query.data?.items ?? [],
    [query.data?.items],
  );
  const agents = useMemo(() => {
    const term = filter.trim().toLocaleLowerCase();
    return allAgents
      .filter((agent) =>
        [
          agent.name,
          agent.description,
          agent.owns,
          agent.mood,
          agent.activeTask,
          agent.oversight,
          ...agentRoleTags(agent),
          agent.teamRole,
          agent.resolvedModel,
          agent.modelTier,
        ]
          .filter(Boolean)
          .join(" ")
          .toLocaleLowerCase()
          .includes(term),
      )
      .sort(byName);
  }, [allAgents, filter]);

  const catalogItems = catalogQuery.data?.items ?? [];

  return (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{
        "aria-label": "Agents",
        className: "page agents-page",
        role: "region",
      }}
    >
      <div className="collection-toolbar">
        <FieldGroup className="min-w-0 flex-1">
          <Field>
            <FieldLabel className="sr-only" htmlFor="agent-search">
              Search agents
            </FieldLabel>
            <InputGroup className="max-w-sm">
              <InputGroupAddon>
                <QuietIcon name="search" />
              </InputGroupAddon>
              <InputGroupInput
                id="agent-search"
                onChange={(event) => setFilter(event.target.value)}
                placeholder="Search agents…"
                type="search"
                value={filter}
              />
            </InputGroup>
          </Field>
        </FieldGroup>
        <span aria-live="polite" className="text-xs text-muted-foreground">
          {query.data ? agentSummary(agents) : ""}
        </span>
        <Button
          aria-label="Refresh agents"
          disabled={query.isFetching}
          onClick={() =>
            void client.invalidateQueries({ queryKey: agentKeys.all })
          }
          size="icon-sm"
          title="Refresh agents"
          type="button"
          variant="ghost"
        >
          <QuietIcon
            name="refresh"
            aria-hidden="true"
            className={
              query.isFetching
                ? "animate-spin motion-reduce:animate-none"
                : undefined
            }
            data-icon="inline-start"
          />
        </Button>
        <Button
          type="button"
          variant="outline"
          onClick={() => setShowCatalog((value) => !value)}
        >
          {showCatalog ? "Hide catalog" : "Starter catalog"}
        </Button>
        <Button type="button" onClick={() => setCreating(true)}>
          <QuietIcon name="plus" data-icon="inline-start" />
          New agent
        </Button>
      </div>

      <ErrorNotice error={resume.error ?? installStarter.error} />
      <AsyncContent
        pending={query.isPending}
        error={query.error}
        retry={query.refetch}
      >
        {agents.length ? (
          <div className="agent-grid">
            {agents.map((agent) => (
              <AgentCard
                agent={agent}
                key={agent.id}
                onResume={(id) => resume.mutate(id)}
                resuming={resume.isPending && resume.variables === agent.id}
                busy={resume.isPending}
              />
            ))}
          </div>
        ) : (
          <EmptyState
            title={filter ? "No matching agents" : "Your team starts here"}
            description={
              filter
                ? "Try another name or role."
                : "New homes start with Main alone. Create a teammate or install a specialist from the starter catalog."
            }
          >
            {filter ? (
              <Button variant="outline" onClick={() => setFilter("")}>
                Clear search
              </Button>
            ) : (
              <div className="flex flex-wrap justify-center gap-2">
                <Button variant="outline" onClick={() => setShowCatalog(true)}>
                  Browse starter catalog
                </Button>
                <Button variant="outline" onClick={() => setCreating(true)}>
                  Create an agent
                </Button>
              </div>
            )}
          </EmptyState>
        )}
      </AsyncContent>

      {showCatalog ? (
        <section
          aria-label="Starter team catalog"
          className="mt-6 flex flex-col gap-3 border-t pt-5"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h2 className="text-sm font-semibold">Starter team catalog</h2>
              <p className="text-xs text-muted-foreground">
                Opt-in anti-generalist specialists with scoped contracts.
                Installed only when you choose.
              </p>
            </div>
          </div>
          <AsyncContent
            pending={catalogQuery.isPending}
            error={catalogQuery.error}
            retry={catalogQuery.refetch}
          >
            <div className="agent-grid">
              {catalogItems.map((item) => (
                <Card key={item.id} size="sm" className="h-full">
                  <CardContent className="flex flex-1">
                    <div className="flex flex-1 flex-col gap-2">
                      <div className="flex items-center justify-between gap-2">
                        <CardTitle>
                          <span className="flex items-center gap-2">
                            <span aria-hidden="true">{item.emoji}</span>
                            <span>{item.name}</span>
                          </span>
                        </CardTitle>
                        <Badge variant="outline">
                          {oversightLabel(item.oversight)}
                        </Badge>
                      </div>
                      <CardDescription>{item.description}</CardDescription>
                      <p className="text-xs text-muted-foreground">
                        <strong>Owns:</strong> {item.owns}
                      </p>
                      <p className="text-xs text-muted-foreground">
                        <strong>Proof:</strong> {item.proofRequirements}
                      </p>
                      <div className="mt-auto flex items-center justify-between gap-2 pt-2">
                        <Badge variant="secondary">{item.modelTier}</Badge>
                        {item.installed ? (
                          <Badge variant="positive">Installed</Badge>
                        ) : (
                          <Button
                            type="button"
                            size="sm"
                            variant="outline"
                            disabled={installStarter.isPending}
                            onClick={() => installStarter.mutate(item.id)}
                          >
                            {installStarter.isPending &&
                            installStarter.variables === item.id
                              ? "Installing…"
                              : "Install"}
                          </Button>
                        )}
                      </div>
                    </div>
                  </CardContent>
                </Card>
              ))}
            </div>
          </AsyncContent>
        </section>
      ) : null}

      <section
        aria-label="Recurring agent loops"
        className="mt-6 border-t pt-5"
      >
        <AgentLoopsPanel agents={allAgents} />
      </section>

      {creating ? <AgentEditor onClose={() => setCreating(false)} /> : null}
    </ScrollArea>
  );
}
