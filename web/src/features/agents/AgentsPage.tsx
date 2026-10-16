import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { QuietIcon } from "@/components/QuietIcon";
import { AgentAvatar } from "./AgentAvatar";
import { Badge } from "@/components/ui/badge";
import {
  Card,
  CardHeader,
  CardTitle,
  CardDescription,
  CardContent,
  CardFooter,
} from "@/components/ui/card";
import { PageHeading } from "@/components/PageHeading";
import { CheckCircle2, PauseCircle, ArrowUpRight } from "lucide-react";
import { Button } from "@/components/ui/button";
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
import { agentsApi, agentKeys, agentProjectLabel, agentRoleTags } from "./api";
import type { Agent } from "./api";
import { AgentEditor } from "./AgentEditor";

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
  const parts = [
    `${agents.length} ${agents.length === 1 ? "agent" : "agents"}`,
  ];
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
  const projectLabel = agentProjectLabel(agent);
  const roleTags = agentRoleTags(agent);
  const assignmentRole =
    !isMain && !roleTags.length
      ? agent.teamRole === "pm"
        ? "PM"
        : agent.teamRole === "specialist"
          ? "Specialist"
          : null
      : null;

  return (
    <Card className="agent-card">
      <CardHeader>
        <Link
          className="agent-card-link"
          aria-label={`Open ${agent.name}`}
          to={`/agents/${encodeURIComponent(agent.id)}`}
        >
          <div className="agent-card-identity">
            <AgentAvatar id={agent.id} />
            <div className="min-w-0 flex-1">
              <CardTitle>
                <h2 className="truncate" title={agent.name}>
                  {agent.name}
                </h2>
              </CardTitle>
              <span
                className="agent-health"
                data-paused={isPaused || undefined}
                title={agent.pausedReason ?? undefined}
              >
                {isPaused ? (
                  <PauseCircle aria-hidden="true" />
                ) : (
                  <CheckCircle2 aria-hidden="true" />
                )}
                {isPaused ? "Paused" : "Healthy"}
              </span>
            </div>
            <ArrowUpRight className="agent-card-open" aria-hidden="true" />
          </div>
          <CardDescription className="line-clamp-2">
            {agent.description ||
              "Open this agent to view its instructions and available tools."}
          </CardDescription>
        </Link>
      </CardHeader>
      <CardContent className="mt-auto">
        <div className="agent-card-model">
          <span>Model</span>
          <span className="truncate" title={agent.resolvedModel || undefined}>
            {agent.resolvedModel || agent.modelTier || "Workspace default"}
          </span>
        </div>
      </CardContent>
      <CardFooter className="agent-card-footer">
        <div className="flex min-w-0 flex-wrap items-center gap-1.5">
          {isMain ? <Badge variant="secondary">Main</Badge> : null}
          {roleTags.map((tag) => (
            <Badge variant="secondary" key={tag}>
              {tag}
            </Badge>
          ))}
          {assignmentRole ? (
            <Badge variant="secondary">{assignmentRole}</Badge>
          ) : null}
          {projectLabel ? (
            <Badge className="max-w-full" variant="outline">
              <QuietIcon name="folder" data-icon="inline-start" />
              <span className="truncate">{projectLabel}</span>
            </Badge>
          ) : null}
          {tools !== null ? (
            <span className="agent-tool-count">
              {tools} {tools === 1 ? "tool" : "tools"}
            </span>
          ) : null}
        </div>
        {isPaused ? (
          <Button
            className="ml-auto"
            size="sm"
            type="button"
            variant="outline"
            disabled={busy}
            onClick={() => onResume(agent.id)}
          >
            {resuming ? "Resuming…" : "Resume"}
          </Button>
        ) : null}
      </CardFooter>
    </Card>
  );
}

export function AgentsPage() {
  const [creating, setCreating] = useState(false);
  const [filter, setFilter] = useState("");
  const client = useQueryClient();
  const query = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
  });
  const resume = useMutation({
    mutationFn: (id: string) => agentsApi.resume(id),
    onSuccess: () => client.invalidateQueries({ queryKey: agentKeys.all }),
  });

  const agents = useMemo(() => {
    const term = filter.trim().toLocaleLowerCase();
    return (query.data?.items ?? [])
      .filter((agent) =>
        [
          agent.name,
          agent.description,
          agentProjectLabel(agent),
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
  }, [filter, query.data?.items]);

  return (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{
        "aria-label": "Agents",
        className: "page agents-page",
        role: "region",
      }}
    >
      <PageHeading
        title="Agents"
        subtitle="A team of specialists, ready to work with Dino."
      >
        <Button type="button" onClick={() => setCreating(true)}>
          <QuietIcon name="plus" data-icon="inline-start" />
          New agent
        </Button>
      </PageHeading>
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
      </div>

      <ErrorNotice error={resume.error} />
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
                ? "Try another name, project, model, or tier."
                : "Add a member with its own instructions, tools, and skills."
            }
          >
            {filter ? (
              <Button variant="outline" onClick={() => setFilter("")}>
                Clear search
              </Button>
            ) : (
              <Button variant="outline" onClick={() => setCreating(true)}>
                Create an agent
              </Button>
            )}
          </EmptyState>
        )}
      </AsyncContent>
      {creating ? <AgentEditor onClose={() => setCreating(false)} /> : null}
    </ScrollArea>
  );
}
