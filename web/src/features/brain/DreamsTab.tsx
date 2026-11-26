import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "@/components/AsyncContent";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardTitle } from "@/components/ui/card";
import { ScrollArea } from "@/components/ui/scroll-area";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { brainKeys, dreamsApi, type DreamChange } from "./api";
import { formatUpdated } from "./brain-model";

function ChangeCard({ change }: { change: DreamChange }) {
  const client = useQueryClient();
  const [rejecting, setRejecting] = useState(false);
  const [reason, setReason] = useState("");

  const invalidate = async () => {
    await Promise.all([
      client.invalidateQueries({ queryKey: brainKeys.dreamJournal }),
      client.invalidateQueries({ queryKey: brainKeys.dreamRecords }),
      client.invalidateQueries({ queryKey: brainKeys.dreamRuns }),
    ]);
  };

  const approveMutation = useMutation({
    mutationFn: () => dreamsApi.approve(change.id, change.baseVersion),
    onSuccess: invalidate,
  });

  const rejectMutation = useMutation({
    mutationFn: () =>
      dreamsApi.reject(change.id, reason.trim() || "Rejected by operator"),
    onSuccess: async () => {
      setRejecting(false);
      await invalidate();
    },
  });

  const undoMutation = useMutation({
    mutationFn: () => dreamsApi.undo(change.id, "Undone by operator"),
    onSuccess: invalidate,
  });

  const canReview = change.status === "waiting" || change.status === "proposed";
  const canUndo = change.status === "applied" || change.status === "approved";

  return (
    <Card size="sm">
      <CardContent>
        <div className="flex flex-wrap items-start justify-between gap-2">
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-1.5">
              <Badge variant="outline">{change.operation}</Badge>
              <Badge
                variant={
                  canReview
                    ? "attention"
                    : canUndo
                      ? "positive"
                      : "secondary"
                }
              >
                {change.status}
              </Badge>
              <span className="text-xs text-muted-foreground">
                {formatUpdated(change.createdAt)}
              </span>
            </div>
            {change.text ? (
              <p className="mt-2 whitespace-pre-wrap text-sm">{change.text}</p>
            ) : null}
            {change.gateReason ? (
              <p className="mt-1 text-xs text-muted-foreground">
                Gate: {change.gateReason}
              </p>
            ) : null}
            {change.reason ? (
              <p className="mt-1 text-xs text-muted-foreground">
                Note: {change.reason}
              </p>
            ) : null}
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            {canReview ? (
              <>
                <Button
                  type="button"
                  size="xs"
                  disabled={approveMutation.isPending}
                  onClick={() => approveMutation.mutate()}
                >
                  Approve
                </Button>
                <Button
                  type="button"
                  size="xs"
                  variant="outline"
                  disabled={rejectMutation.isPending}
                  onClick={() => setRejecting((v) => !v)}
                >
                  Reject
                </Button>
              </>
            ) : null}
            {canUndo ? (
              <Button
                type="button"
                size="xs"
                variant="outline"
                disabled={undoMutation.isPending}
                onClick={() => undoMutation.mutate()}
              >
                Undo
              </Button>
            ) : null}
          </div>
        </div>

        {rejecting ? (
          <div className="mt-2 flex gap-2">
            <input
              type="text"
              className="h-7 flex-1 rounded-md border border-input bg-transparent px-2 text-xs outline-none"
              placeholder="Reason for rejecting…"
              value={reason}
              onChange={(e) => setReason(e.target.value)}
            />
            <Button
              type="button"
              size="xs"
              variant="destructive"
              disabled={rejectMutation.isPending}
              onClick={() => rejectMutation.mutate()}
            >
              Confirm reject
            </Button>
          </div>
        ) : null}

        <ErrorNotice
          error={
            approveMutation.error ??
            rejectMutation.error ??
            undoMutation.error
          }
        />
      </CardContent>
    </Card>
  );
}

export function DreamsTab() {
  const [section, setSection] = useState<"journal" | "records" | "runs">(
    "journal",
  );

  const runsQuery = useQuery({
    queryKey: brainKeys.dreamRuns,
    queryFn: ({ signal }) => dreamsApi.runs(signal),
  });
  const journalQuery = useQuery({
    queryKey: brainKeys.dreamJournal,
    queryFn: ({ signal }) => dreamsApi.journal(signal),
  });
  const recordsQuery = useQuery({
    queryKey: brainKeys.dreamRecords,
    queryFn: ({ signal }) => dreamsApi.records(signal),
  });

  const changes = journalQuery.data?.changes ?? [];
  const records = recordsQuery.data?.records ?? [];
  const runs = runsQuery.data?.runs ?? [];

  return (
    <ScrollArea className="min-h-0 flex-1" viewportProps={{ className: "page" }}>
      <div className="mx-auto flex w-full max-w-3xl flex-col gap-4 pb-8">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h1 className="text-base font-semibold">Overnight Memory Consolidation</h1>
            <p className="text-xs text-muted-foreground">
              Review memory & guidance proposals distilled by background dream
              cycles.
            </p>
          </div>
          <ToggleGroup
            variant="segmented"
            size="sm"
            value={[section]}
            aria-label="Dreams section"
            onValueChange={(values) => {
              const next = values[0];
              if (next === "journal" || next === "records" || next === "runs") {
                setSection(next);
              }
            }}
          >
            <ToggleGroupItem value="journal">
              Proposals ({changes.length})
            </ToggleGroupItem>
            <ToggleGroupItem value="records">
              Derived ({records.length})
            </ToggleGroupItem>
            <ToggleGroupItem value="runs">Runs ({runs.length})</ToggleGroupItem>
          </ToggleGroup>
        </div>

        {section === "journal" ? (
          <AsyncContent
            pending={journalQuery.isPending}
            error={journalQuery.error}
            retry={journalQuery.refetch}
          >
            {changes.length === 0 ? (
              <EmptyState
                title="No dream proposals yet"
                description="When overnight consolidation extracts lessons or conflicts, proposals appear here for review."
              />
            ) : (
              <div className="flex flex-col gap-2.5">
                {changes.map((change) => (
                  <ChangeCard key={change.id} change={change} />
                ))}
              </div>
            )}
          </AsyncContent>
        ) : section === "records" ? (
          <AsyncContent
            pending={recordsQuery.isPending}
            error={recordsQuery.error}
            retry={recordsQuery.refetch}
          >
            {records.length === 0 ? (
              <EmptyState
                title="No derived records yet"
                description="Approved memories and guidance items from dream cycles appear here."
              />
            ) : (
              <div className="flex flex-col gap-2.5">
                {records.map((rec) => (
                  <Card key={rec.id} size="sm">
                    <CardContent>
                      <div className="flex flex-wrap items-center gap-1.5">
                        <Badge variant="outline">{rec.kind}</Badge>
                        <Badge variant="secondary">{rec.status}</Badge>
                        {rec.attribute ? (
                          <Badge variant="outline">{rec.attribute}</Badge>
                        ) : null}
                        <span className="text-xs text-muted-foreground">
                          v{rec.version} · {formatUpdated(rec.updatedAt)}
                        </span>
                      </div>
                      <p className="mt-2 whitespace-pre-wrap text-sm">
                        {rec.text}
                      </p>
                    </CardContent>
                  </Card>
                ))}
              </div>
            )}
          </AsyncContent>
        ) : (
          <AsyncContent
            pending={runsQuery.isPending}
            error={runsQuery.error}
            retry={runsQuery.refetch}
          >
            {runs.length === 0 ? (
              <EmptyState
                title="No dream runs recorded"
                description="Consolidation cycles run automatically during idle periods."
              />
            ) : (
              <div className="flex flex-col gap-2.5">
                {runs.map((run) => (
                  <Card key={run.id} size="sm">
                    <CardContent>
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex items-center gap-2">
                          <CardTitle>{run.trigger}</CardTitle>
                          <Badge variant="outline">{run.status}</Badge>
                        </div>
                        <span className="text-xs text-muted-foreground">
                          {formatUpdated(run.startedAt)}
                        </span>
                      </div>
                      <p className="mt-1 text-xs text-muted-foreground">
                        {run.observations} observations · {run.operations}{" "}
                        operations · {run.approvals} approvals
                        {run.detail ? ` — ${run.detail}` : ""}
                      </p>
                    </CardContent>
                  </Card>
                ))}
              </div>
            )}
          </AsyncContent>
        )}
      </div>
    </ScrollArea>
  );
}
