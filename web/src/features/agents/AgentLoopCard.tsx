import { useQuery } from "@tanstack/react-query";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardTitle,
} from "@/components/ui/card";
import { ErrorNotice } from "@/components/AsyncContent";
import { agentsApi, type AgentLoop, type AgentLoopRun } from "./api";
import { formatSchedule, formatStamp } from "./loopSchedule";

function LoopHistory({ loopId }: { loopId: string }) {
  const runsQuery = useQuery({
    queryKey: ["agent-loop-runs", loopId],
    queryFn: ({ signal }) => agentsApi.listLoopRuns(loopId, 10, signal),
    refetchInterval: 5000,
  });

  if (runsQuery.isPending) {
    return (
      <p className="mt-2 text-xs text-muted-foreground">Loading run history…</p>
    );
  }
  if (runsQuery.error) {
    return <ErrorNotice error={runsQuery.error} />;
  }
  const runs: AgentLoopRun[] = runsQuery.data?.items ?? [];
  if (runs.length === 0) {
    return (
      <p className="mt-2 text-sm text-muted-foreground">
        No runs recorded yet.
      </p>
    );
  }
  return (
    <div className="mt-2 flex flex-col gap-1.5 border-t border-hair pt-2">
      {runs.map((run) => (
        <div
          key={run.id}
          className="flex flex-wrap items-baseline justify-between gap-2 text-xs"
        >
          <div className="flex min-w-0 items-center gap-1.5">
            <Badge
              variant={
                run.status === "failed"
                  ? "destructive"
                  : run.status === "quiet"
                    ? "secondary"
                    : "outline"
              }
            >
              {run.status}
            </Badge>
            <span className="truncate text-muted-foreground">
              {run.error || run.summary || "Dispatched"}
            </span>
          </div>
          <span className="text-xs text-muted-foreground">
            {formatStamp(run.startedAt)}
          </span>
        </div>
      ))}
    </div>
  );
}

export function AgentLoopCard({
  loop,
  showAgentBadge,
  rowBusy,
  historyOpen,
  confirmingDelete,
  onRun,
  onEdit,
  onToggle,
  onToggleHistory,
  onRequestDelete,
  onConfirmDelete,
  onCancelDelete,
}: {
  loop: AgentLoop;
  showAgentBadge: boolean;
  rowBusy: boolean;
  historyOpen: boolean;
  confirmingDelete: boolean;
  onRun: () => void;
  onEdit: () => void;
  onToggle: () => void;
  onToggleHistory: () => void;
  onRequestDelete: () => void;
  onConfirmDelete: () => void;
  onCancelDelete: () => void;
}) {
  return (
    <Card size="sm">
      <CardContent>
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-1.5">
              <CardTitle>{loop.name}</CardTitle>
              {showAgentBadge ? (
                <Badge variant="outline">
                  {loop.agentId === "main" ? "Dino" : loop.agentId}
                </Badge>
              ) : null}
              <Badge variant="secondary">{formatSchedule(loop)}</Badge>
              <Badge variant={loop.enabled ? "positive" : "outline"}>
                {loop.enabled ? "Enabled" : "Disabled"}
              </Badge>
              {loop.quietIfEmpty ? (
                <Badge variant="outline">Quiet if empty</Badge>
              ) : null}
              {loop.lastStatus ? (
                <Badge
                  variant={
                    loop.lastStatus === "skipped_paused"
                      ? "attention"
                      : loop.lastStatus === "failed"
                        ? "destructive"
                        : "outline"
                  }
                >
                  {loop.lastStatus}
                </Badge>
              ) : null}
            </div>
            <CardDescription>
              <span className="mt-1 line-clamp-2">{loop.prompt}</span>
            </CardDescription>
            {(loop.lastRunAt || loop.nextRunAt) && (
              <p className="mt-1 text-xs text-muted-foreground">
                {loop.lastRunAt ? `Last: ${formatStamp(loop.lastRunAt)}` : ""}
                {loop.lastRunAt && loop.nextRunAt ? " · " : ""}
                {loop.nextRunAt ? `Next: ${formatStamp(loop.nextRunAt)}` : ""}
              </p>
            )}
            {loop.lastError ? (
              <p className="mt-1 text-xs text-destructive">{loop.lastError}</p>
            ) : null}
          </div>
          <div className="flex flex-wrap items-center gap-1">
            <Button
              type="button"
              size="xs"
              variant="outline"
              disabled={rowBusy}
              onClick={onRun}
            >
              Run now
            </Button>
            <Button
              type="button"
              size="xs"
              variant="ghost"
              disabled={rowBusy}
              onClick={onEdit}
            >
              Edit
            </Button>
            <Button
              type="button"
              size="xs"
              variant="ghost"
              disabled={rowBusy}
              onClick={onToggle}
            >
              {loop.enabled ? "Disable" : "Enable"}
            </Button>
            <Button
              type="button"
              size="xs"
              variant="ghost"
              onClick={onToggleHistory}
            >
              {historyOpen ? "Hide runs" : "Runs"}
            </Button>
            {!confirmingDelete ? (
              <Button
                type="button"
                size="xs"
                variant="ghost"
                disabled={rowBusy}
                onClick={onRequestDelete}
              >
                Delete
              </Button>
            ) : (
              <>
                <Button
                  type="button"
                  size="xs"
                  variant="destructive"
                  disabled={rowBusy}
                  onClick={onConfirmDelete}
                >
                  Confirm
                </Button>
                <Button
                  type="button"
                  size="xs"
                  variant="ghost"
                  disabled={rowBusy}
                  onClick={onCancelDelete}
                >
                  Cancel
                </Button>
              </>
            )}
          </div>
        </div>
        {historyOpen ? <LoopHistory loopId={loop.id} /> : null}
      </CardContent>
    </Card>
  );
}
