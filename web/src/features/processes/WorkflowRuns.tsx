import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { taskKeys, tasksApi } from "../tasks/api";
import { stateLabel } from "../tasks/taskState";
import { workflowKeys, workflowsApi } from "../workflows/api";

export function WorkflowRuns() {
  const [historyOpen, setHistoryOpen] = useState(false);
  const tasks = useQuery({
    queryKey: taskKeys.list(),
    queryFn: ({ signal }) => tasksApi.list("", signal),
    refetchOnMount: "always",
    refetchInterval: 5000,
  });
  const items = [...(tasks.data?.items ?? [])].sort((a, b) =>
    b.updatedAt.localeCompare(a.updatedAt),
  );

  return (
    <section aria-labelledby="recent-tasks-heading" className="space-y-3">
      <h2 id="recent-tasks-heading" className="font-semibold">
        Recent tasks
      </h2>
      {tasks.isPending ? (
        <div
          role="status"
          className="flex items-center gap-2 text-sm text-muted-foreground"
        >
          <Spinner /> Loading tasks…
        </div>
      ) : tasks.error ? (
        <div role="alert" className="flex flex-wrap items-center gap-3 text-sm">
          <span>Unable to load tasks.</span>
          <Button
            variant="outline"
            size="sm"
            disabled={tasks.isFetching}
            onClick={() => void tasks.refetch()}
          >
            Retry
          </Button>
        </div>
      ) : items.length === 0 ? (
        <p className="text-sm text-muted-foreground">No tasks yet.</p>
      ) : (
        <ul className="divide-y rounded-lg border">
          {items.map((task) => (
            <li key={task.id}>
              <Link
                to={`/tasks/${encodeURIComponent(task.id)}`}
                className="flex min-w-0 flex-wrap items-center justify-between gap-2 rounded-md p-3 text-sm hover:bg-muted focus-visible:outline focus-visible:outline-2 focus-visible:outline-ring"
              >
                <span className="min-w-0 [overflow-wrap:anywhere]">
                  {task.title || "Untitled task"}
                </span>
                <Badge variant="outline">{stateLabel(task.state)}</Badge>
              </Link>
            </li>
          ))}
        </ul>
      )}
      <details
        className="border-t pt-3"
        onToggle={(event) => setHistoryOpen(event.currentTarget.open)}
      >
        <summary className="cursor-pointer font-medium">
          Previous execution records
        </summary>
        <p className="mt-2 text-sm text-muted-foreground">
          Includes older runs and execution records from tasks.
        </p>
        {historyOpen ? <PreviousExecutions /> : null}
      </details>
    </section>
  );
}

function PreviousExecutions() {
  const executions = useQuery({
    queryKey: workflowKeys.all,
    queryFn: ({ signal }) => workflowsApi.list(signal),
    refetchOnMount: "always",
  });
  const items = [...(executions.data?.items ?? [])].sort((a, b) =>
    b.updatedAt.localeCompare(a.updatedAt),
  );
  const labels: Record<string, string> = {
    queued: "Queued",
    executing: "Running",
    waiting_for_input: "Paused",
    completed: "Completed",
    failed: "Failed",
    cancelling: "Cancelling",
    cancelled: "Cancelled",
    unknown: "Needs attention",
  };

  if (executions.isPending) {
    return (
      <div
        role="status"
        className="mt-3 flex items-center gap-2 text-sm text-muted-foreground"
      >
        <Spinner /> Loading execution records…
      </div>
    );
  }
  if (executions.error) {
    return (
      <div
        role="alert"
        className="mt-3 flex flex-wrap items-center gap-3 text-sm"
      >
        <span>Unable to load execution records.</span>
        <Button
          variant="outline"
          size="sm"
          disabled={executions.isFetching}
          onClick={() => void executions.refetch()}
        >
          Retry
        </Button>
      </div>
    );
  }
  if (items.length === 0) {
    return (
      <p className="mt-3 text-sm text-muted-foreground">
        No execution records yet.
      </p>
    );
  }
  return (
    <ul className="mt-3 divide-y rounded-lg border">
      {items.map((execution) => (
        <li key={execution.workflowId}>
          <Link
            to={`/workflows/${encodeURIComponent(execution.workflowId)}`}
            className="flex min-w-0 flex-wrap items-center justify-between gap-2 rounded-md p-3 text-sm hover:bg-muted focus-visible:outline focus-visible:outline-2 focus-visible:outline-ring"
          >
            <span className="min-w-0 [overflow-wrap:anywhere]">
              {execution.objective || "Untitled execution"}
            </span>
            <Badge variant="outline">
              {labels[execution.state] ?? execution.state.replaceAll("_", " ")}
            </Badge>
          </Link>
        </li>
      ))}
    </ul>
  );
}
