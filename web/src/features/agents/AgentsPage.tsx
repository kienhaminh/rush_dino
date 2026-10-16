import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { QuietIcon } from "@/components/QuietIcon";
import { AgentAvatar } from "./AgentAvatar";
import { Badge } from "@/components/ui/badge";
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
    <div className="flex h-full flex-col gap-[14px] rounded-[12px] border border-border bg-card p-[18px] text-card-foreground transition-colors hover:bg-muted/20">
      <Link
        aria-label={`Open ${agent.name}`}
        className="flex flex-col gap-[14px] rounded-lg outline-none focus-visible:ring-2 focus-visible:ring-ring"
        to={`/agents/${encodeURIComponent(agent.id)}`}
      >
        <div className="relative flex min-w-0 items-center gap-3">
          <AgentAvatar id={agent.id} />
          <div className="min-w-0 flex-1">
            <div
              className="truncate pr-[66px] text-[14px] font-semibold leading-[17px]"
              title={agent.name}
            >
              {agent.name}
            </div>
          </div>
          <span
            className="absolute right-0 top-0.5 inline-flex items-center gap-1.5 text-[11.5px] leading-[14px] text-muted-foreground"
            title={agent.pausedReason ?? undefined}
          >
            <span
              aria-hidden="true"
              className={
                isPaused
                  ? "size-1.5 rounded-full bg-destructive"
                  : "size-1.5 rounded-full bg-emerald-500 dark:bg-emerald-400"
              }
            />
            {isPaused ? "Paused" : "Healthy"}
          </span>
        </div>
        <p className="-mb-0.5 -mt-px line-clamp-2 min-h-[38px] text-[13px] leading-[19px] text-muted-foreground">
          {agent.description}
        </p>
      </Link>
      <div className="mt-auto flex min-h-6 flex-wrap items-center gap-1.5">
        {isMain ? <Badge className="h-5 px-2 text-xs">Main</Badge> : null}
        {roleTags.map((tag) => (
          <Badge className="h-5 px-2 text-xs" key={tag}>
            {tag}
          </Badge>
        ))}
        {assignmentRole ? (
          <>
            <Badge className="h-5 px-2 text-xs">{assignmentRole}</Badge>
            {projectLabel ? (
              <Badge className="h-5 max-w-full px-2 text-xs" variant="outline">
                <QuietIcon name="folder" className="size-3" />
                <span className="truncate">{projectLabel}</span>
              </Badge>
            ) : null}
          </>
        ) : null}
        {tools !== null ? (
          <Badge className="h-5 px-2 text-xs" variant="outline">
            {tools} {tools === 1 ? "tool" : "tools"}
          </Badge>
        ) : null}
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
      </div>
    </div>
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
        className: "page flex flex-col gap-4",
        role: "region",
      }}
    >
      <h1 className="sr-only">Agents</h1>
      <div className="flex flex-wrap items-center gap-2">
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
        <Button size="sm" type="button" onClick={() => setCreating(true)}>
          <QuietIcon name="plus" data-icon="inline-start" />
          New agent
        </Button>
      </div>

      <ErrorNotice error={resume.error} />
      <AsyncContent
        pending={query.isPending}
        error={query.error}
        retry={query.refetch}
      >
        {agents.length ? (
          <div className="grid grid-cols-[repeat(auto-fill,minmax(min(100%,280px),1fr))] items-stretch gap-3">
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
          />
        )}
      </AsyncContent>
      {creating ? <AgentEditor onClose={() => setCreating(false)} /> : null}
    </ScrollArea>
  );
}
