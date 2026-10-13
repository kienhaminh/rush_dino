import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { NativeSelect } from "@/components/ui/native-select";
import { agentsApi, agentKeys } from "../agents/api";
import { projectsApi, projectKeys } from "../projects/api";
import {
  workflowsApi,
  workflowKeys,
  type WorkflowDetail,
  type WorkflowSummary,
} from "../workflows/api";
import { MarkdownContent } from "../chat/MarkdownContent";
import { TaskEditor } from "./TaskEditor";

function taskColumn(state: string) {
  if (state === "queued") return "Draft";
  if (state === "executing") return "Running";
  if (state === "completed") return "Done";
  if (state === "cancelled") return "Cancelled";
  return "Needs attention";
}
const columns = ["Draft", "Running", "Needs attention", "Done", "Cancelled"];

export function TasksPage() {
  const client = useQueryClient();
  const [projectId, setProject] = useState("");
  const [agentId, setAgent] = useState("");
  const [editing, setEditing] = useState<WorkflowDetail | "new" | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const agents = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
  });
  const projects = useQuery({
    queryKey: projectKeys.all,
    queryFn: ({ signal }) => projectsApi.list(signal),
  });
  const tasks = useQuery({
    queryKey: [...workflowKeys.all, "tasks", projectId, agentId],
    queryFn: ({ signal }) => workflowsApi.tasks({ projectId, agentId }, signal),
    refetchInterval: 3000,
  });
  async function act(task: WorkflowSummary, action: "edit" | "start") {
    setBusy(true);
    setError("");
    try {
      const detail = await workflowsApi.get(task.workflowId);
      if (action === "edit") {
        if (
          !detail.availableActions.includes("revise") ||
          detail.state !== "queued" ||
          detail.reason !== "draft"
        )
          throw new Error(
            "Only an idle draft can be edited here. Open workflow for recovery.",
          );
        setEditing(detail);
      } else {
        if (!detail.availableActions.includes("start"))
          throw new Error(
            "This task can no longer start. Refresh its workflow.",
          );
        await workflowsApi.command(task.workflowId, {
          action: "start",
          commandId: crypto.randomUUID(),
          expectedVersion: detail.workflowVersion,
        });
        await client.invalidateQueries({ queryKey: workflowKeys.all });
      }
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }
  return (
    <section
      className="flex min-h-0 min-w-0 flex-1 flex-col"
      aria-label="Tasks"
    >
      <div className="flex shrink-0 flex-wrap items-center gap-3 border-b p-4">
        <h1 className="text-lg font-semibold">Tasks</h1>
        <NativeSelect
          aria-label="Filter Project"
          value={projectId}
          onChange={(e) => setProject(e.target.value)}
        >
          <option value="">All Projects</option>
          {projects.data?.items.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
        </NativeSelect>
        <NativeSelect
          aria-label="Filter Agent"
          value={agentId}
          onChange={(e) => setAgent(e.target.value)}
        >
          <option value="">All Agents</option>
          {agents.data?.items.map((a) => (
            <option key={a.id} value={a.id}>
              {a.name}
            </option>
          ))}
        </NativeSelect>
        <Button
          disabled={!agents.data || !projects.data || busy}
          onClick={() => setEditing("new")}
        >
          New task
        </Button>
      </div>
      <ScrollArea
        className="min-h-0 flex-1"
        viewportProps={{ tabIndex: 0, "aria-label": "Task board" }}
      >
        <div className="space-y-4 p-4">
          <p className="text-sm text-muted-foreground">
            Assign work to your Agents and follow it through to a verified
            result. Showing up to 200 matching tasks.
          </p>
          {(error || tasks.isError || agents.isError || projects.isError) && (
            <div role="alert" className="text-destructive">
              {error || "Unable to load tasks or assignments."}{" "}
              <Button
                variant="outline"
                onClick={() => {
                  setError("");
                  void tasks.refetch();
                  void agents.refetch();
                  void projects.refetch();
                }}
              >
                Retry
              </Button>
            </div>
          )}
          {tasks.isPending ? (
            <p role="status">Loading tasks…</p>
          ) : tasks.data?.items.length === 0 ? (
            <p>
              No tasks match these filters. Create a task with an existing
              Project and Agent.
            </p>
          ) : null}
          <div className="grid min-w-0 grid-cols-1 items-start gap-4 md:grid-cols-2 lg:grid-cols-5">
            {columns.map((column) => (
              <section
                key={column}
                aria-label={column}
                className="min-w-0 space-y-3 rounded-xl bg-muted/40 p-3 lg:min-h-56"
              >
                <h2 className="font-semibold">
                  {column}{" "}
                  <span className="text-muted-foreground">
                    {tasks.data?.items.filter(
                      (t) => taskColumn(t.state) === column,
                    ).length ?? 0}
                  </span>
                </h2>
                {tasks.data?.items
                  .filter((t) => taskColumn(t.state) === column)
                  .map((task) => (
                    <article
                      key={task.workflowId}
                      data-task-id={task.workflowId}
                      className="min-w-0 space-y-3 rounded-lg border bg-card p-3 text-sm [overflow-wrap:anywhere]"
                    >
                      <h3
                        className="line-clamp-3 font-semibold whitespace-pre-wrap"
                        title={task.objective}
                      >
                        {task.objective}
                      </h3>
                      <p>
                        {projects.data?.items.find(
                          (p) => p.id === task.projectId,
                        )?.name ??
                          task.projectId ??
                          "No Project"}
                      </p>
                      <p>
                        {(task.nodeCount ?? 0) > 1
                          ? "Multiple nodes · Agents: "
                          : "Agent: "}
                        {task.agentIds
                          ?.map(
                            (id) =>
                              agents.data?.items.find((a) => a.id === id)
                                ?.name ?? id,
                          )
                          .join(", ") || "Unassigned"}
                      </p>
                      <p className="text-muted-foreground">
                        {task.state === "queued"
                          ? "Ready to start"
                          : task.state === "executing"
                            ? "Agent is working"
                            : task.state === "completed"
                              ? "Verified complete"
                              : task.state === "unknown"
                                ? "Execution needs review"
                                : task.state.replaceAll("_", " ")}
                      </p>
                      <div className="flex flex-wrap gap-2">
                        {task.taskEditable &&
                          task.state === "queued" &&
                          task.reason === "draft" && (
                            <>
                              <Button
                                size="sm"
                                variant="outline"
                                disabled={busy}
                                onClick={() => void act(task, "edit")}
                              >
                                Edit draft
                              </Button>
                              <Button
                                size="sm"
                                disabled={busy}
                                onClick={() => void act(task, "start")}
                              >
                                Start
                              </Button>
                            </>
                          )}
                        <Link
                          className="text-primary underline"
                          to={`/workflows/${encodeURIComponent(task.workflowId)}`}
                        >
                          Open workflow{task.nodeCount === 1 ? " / result" : ""}
                        </Link>
                      </div>
                      {task.nodeCount === 1 && task.state !== "queued" && (
                        <TaskResult id={task.workflowId} />
                      )}
                    </article>
                  ))}
              </section>
            ))}
          </div>
        </div>
      </ScrollArea>
      {editing && (
        <TaskEditor
          detail={editing === "new" ? undefined : editing}
          agents={agents.data?.items ?? []}
          projects={projects.data?.items ?? []}
          onClose={() => setEditing(null)}
          onSaved={async () => {
            setEditing(null);
            await client.invalidateQueries({ queryKey: workflowKeys.all });
          }}
        />
      )}
    </section>
  );
}

function TaskResult({ id }: { id: string }) {
  const [open, setOpen] = useState(false);
  const detail = useQuery({
    queryKey: workflowKeys.detail(id),
    queryFn: ({ signal }) => workflowsApi.get(id, signal),
    enabled: open,
    refetchInterval: (query) =>
      open &&
      ["executing", "cancelling"].includes(query.state.data?.state ?? "")
        ? 3000
        : false,
  });
  const nodeId = detail.data?.graph.nodes[0]?.id;
  const attempts = detail.data?.attempts.filter(
    (a) => a.revisionId === detail.data.revisionId && a.nodeId === nodeId,
  );
  const latest = attempts?.sort((a, b) => a.ordinal - b.ordinal).at(-1);
  let output = latest?.output ?? "No persisted output yet.";
  try {
    const value: unknown = JSON.parse(output);
    output = typeof value === "string" ? value : JSON.stringify(value, null, 2);
  } catch {
    /* Legacy outputs may already be plain text. */
  }
  return (
    <details onToggle={(event) => setOpen(event.currentTarget.open)}>
      <summary className="cursor-pointer text-muted-foreground">
        Result / error
      </summary>
      {open &&
        (detail.isPending ? (
          <p>Loading result…</p>
        ) : detail.isError ? (
          <p role="alert">
            Result unavailable.
            <Button variant="outline" onClick={() => void detail.refetch()}>
              Retry result
            </Button>
          </p>
        ) : (
          <ScrollArea
            className="mt-3 max-h-48"
            viewportProps={{
              tabIndex: 0,
              "aria-label": "Task result",
              className: "max-h-48",
            }}
          >
            <div className="pr-3 text-xs [overflow-wrap:anywhere]">
              {latest?.error ? (
                <p role="alert">{latest.error}</p>
              ) : (
                <MarkdownContent content={output} />
              )}
            </div>
          </ScrollArea>
        ))}
    </details>
  );
}
