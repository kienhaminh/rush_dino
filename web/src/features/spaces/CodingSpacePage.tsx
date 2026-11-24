import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "../../components/AsyncContent";
import { DetailSection, PageHeading } from "../../components/PageHeading";
import { agentKeys, agentsApi } from "../agents/api";
import { brainKeys } from "../brain/api";
import {
  spaceKeys,
  spacesApi,
  type CodingRepo,
  type CodingRun,
  type CodingWorkItem,
} from "./api";

export function CodingSpacePage() {
  const client = useQueryClient();

  const spaces = useQuery({
    queryKey: spaceKeys.all,
    queryFn: ({ signal }) => spacesApi.list(signal),
  });

  const coding = Array.isArray(spaces.data)
    ? spaces.data.find((space) => space.id === "coding")
    : undefined;
  const enabled = coding?.enabled === true;

  const enable = useMutation({
    mutationFn: () => spacesApi.toggle("coding", true),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: spaceKeys.all });
      void client.invalidateQueries({ queryKey: agentKeys.all });
      void client.invalidateQueries({ queryKey: brainKeys.skills });
    },
  });

  const repos = useQuery({
    queryKey: spaceKeys.query("coding", "coding_list_repos"),
    queryFn: ({ signal }) =>
      spacesApi.query<{ repos: CodingRepo[] }>(
        "coding",
        "coding_list_repos",
        {},
        signal,
      ),
    enabled,
  });

  const tasks = useQuery({
    queryKey: spaceKeys.query("coding", "coding_list_tasks"),
    queryFn: ({ signal }) =>
      spacesApi.query<{ tasks: CodingWorkItem[] }>(
        "coding",
        "coding_list_tasks",
        {},
        signal,
      ),
    enabled,
  });

  const runs = useQuery({
    queryKey: spaceKeys.query("coding", "coding_list_runs"),
    queryFn: ({ signal }) =>
      spacesApi.query<{ runs: CodingRun[] }>(
        "coding",
        "coding_list_runs",
        {},
        signal,
      ),
    enabled,
  });

  const agents = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
    enabled,
  });

  const codingAgents = (agents.data?.items ?? []).filter(
    (agent) => agent.spaceOwner === "coding",
  );
  const repoItems = repos.data?.repos ?? [];
  const taskItems = tasks.data?.tasks ?? [];
  const runItems = runs.data?.runs ?? [];

  return (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{
        "aria-label": "Coding Space",
        className: "page",
        role: "region",
      }}
    >
      <div className="mb-3">
        <Button
          variant="link"
          size="sm"
          nativeButton={false}
          render={<Link to="/spaces" />}
        >
          ← Spaces
        </Button>
      </div>
      <PageHeading
        title="Coding Space"
        subtitle="Tracked repositories, work items, execution runs, and coding Space teammates."
      />

      <ErrorNotice error={enable.error} />

      <AsyncContent
        pending={spaces.isPending}
        error={spaces.error}
        retry={spaces.refetch}
      >
        {!enabled ? (
          <EmptyState
            title="Coding Space is off"
            description={
              coding?.error ??
              "Enable the coding Space to install its tables, query tools, coding-workflow skill, and specialist teammates."
            }
          >
            <Button
              type="button"
              disabled={enable.isPending}
              onClick={() => enable.mutate()}
            >
              {enable.isPending ? "Enabling…" : "Enable coding Space"}
            </Button>
          </EmptyState>
        ) : (
          <AsyncContent
            pending={repos.isPending || tasks.isPending || runs.isPending}
            error={repos.error ?? tasks.error ?? runs.error}
            retry={() => {
              void repos.refetch();
              void tasks.refetch();
              void runs.refetch();
            }}
          >
            <div className="flex flex-col gap-6">
              <DetailSection title="Space teammates">
                {codingAgents.length ? (
                  <div className="grid gap-3 md:grid-cols-3">
                    {codingAgents.map((agent) => (
                      <Card key={agent.id} size="sm">
                        <CardHeader>
                          <CardTitle>
                            <span className="flex items-center justify-between gap-2 text-sm">
                              <Link
                                className="hover:underline"
                                to={`/agents/${encodeURIComponent(agent.id)}`}
                              >
                                {agent.emoji} {agent.name}
                              </Link>
                              <Badge variant="secondary">coding</Badge>
                            </span>
                          </CardTitle>
                        </CardHeader>
                        <CardContent>
                          <p className="text-xs text-muted-foreground">
                            {agent.description}
                          </p>
                        </CardContent>
                      </Card>
                    ))}
                  </div>
                ) : (
                  <p className="text-sm text-muted-foreground">
                    No active coding teammates found.
                  </p>
                )}
              </DetailSection>

              <DetailSection title="Repositories">
                {repoItems.length ? (
                  <div className="flex flex-col gap-2">
                    {repoItems.map((repo) => (
                      <div
                        key={repo.id}
                        className="flex flex-wrap items-center justify-between gap-2 border-b py-2 last:border-0"
                      >
                        <div>
                          <strong>{repo.name}</strong>
                          <p className="font-mono text-xs text-muted-foreground">
                            {repo.path}
                          </p>
                        </div>
                        <Badge variant="outline">{repo.defaultBranch}</Badge>
                      </div>
                    ))}
                  </div>
                ) : (
                  <p className="text-sm text-muted-foreground">
                    No repositories tracked yet.
                  </p>
                )}
              </DetailSection>

              <DetailSection title="Work items">
                {taskItems.length ? (
                  <div className="flex flex-col gap-2">
                    {taskItems.map((item) => (
                      <div
                        key={item.id}
                        className="flex flex-wrap items-center justify-between gap-2 border-b py-2 last:border-0"
                      >
                        <div>
                          <strong>{item.title}</strong>
                          {item.assignedAgent ? (
                            <p className="text-xs text-muted-foreground">
                              Assigned: {item.assignedAgent}
                            </p>
                          ) : null}
                        </div>
                        <div className="flex items-center gap-2">
                          <Badge variant="outline">{item.priority}</Badge>
                          <Badge variant="secondary">{item.status}</Badge>
                        </div>
                      </div>
                    ))}
                  </div>
                ) : (
                  <p className="text-sm text-muted-foreground">
                    No coding work items yet.
                  </p>
                )}
              </DetailSection>

              <DetailSection title="Recent runs">
                {runItems.length ? (
                  <div className="flex flex-col gap-2">
                    {runItems.map((run) => (
                      <div
                        key={run.id}
                        className="flex flex-wrap items-center justify-between gap-2 border-b py-2 last:border-0"
                      >
                        <div>
                          <strong className="font-mono text-xs">
                            {run.id}
                          </strong>
                          <p className="text-xs text-muted-foreground">
                            {run.agentId} · {run.summary || "Running"}
                          </p>
                        </div>
                        <Badge variant="secondary">{run.status}</Badge>
                      </div>
                    ))}
                  </div>
                ) : (
                  <p className="text-sm text-muted-foreground">
                    No coding runs recorded yet.
                  </p>
                )}
              </DetailSection>
            </div>
          </AsyncContent>
        )}
      </AsyncContent>
    </ScrollArea>
  );
}
