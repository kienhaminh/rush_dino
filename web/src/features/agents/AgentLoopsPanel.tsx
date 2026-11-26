import { useId, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardTitle,
} from "@/components/ui/card";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { NumberInput } from "@/components/ui/number-input";
import { parseFormattedNumber } from "@/lib/numberFormat";
import { Textarea } from "@/components/ui/textarea";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "../../components/AsyncContent";
import { agentsApi, agentKeys } from "./api";
import type { Agent, AgentLoop, AgentLoopRun } from "./api";

const selectClassName =
  "h-8 w-full rounded-md border border-input bg-transparent px-2.5 text-sm outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50";

type SchedulePreset =
  | "hourly"
  | "daily_morning"
  | "weekdays_9am"
  | "weekly_friday"
  | "interval"
  | "cron";

const PRESET_CRON: Partial<Record<SchedulePreset, string>> = {
  hourly: "0 * * * *",
  daily_morning: "0 7 * * *",
  weekdays_9am: "0 9 * * 1-5",
  weekly_friday: "0 9 * * 5",
};

function detectPreset(loop?: AgentLoop): SchedulePreset {
  if (!loop) return "daily_morning";
  if (loop.cronExpr === "0 * * * *") return "hourly";
  if (loop.cronExpr === "0 7 * * *") return "daily_morning";
  if (loop.cronExpr === "0 9 * * 1-5") return "weekdays_9am";
  if (loop.cronExpr === "0 9 * * 5") return "weekly_friday";
  return loop.cronExpr ? "cron" : "interval";
}

function formatSchedule(loop: AgentLoop): string {
  const tz = loop.timezone ? ` (${loop.timezone})` : "";
  if (loop.cronExpr) {
    if (loop.cronExpr === "0 * * * *") return `Hourly${tz}`;
    if (loop.cronExpr === "0 7 * * *") return `Daily 07:00${tz}`;
    if (loop.cronExpr === "0 9 * * 1-5") return `Weekdays 09:00${tz}`;
    if (loop.cronExpr === "0 9 * * 5") return `Fridays 09:00${tz}`;
    return `Cron: ${loop.cronExpr}${tz}`;
  }
  const secs = loop.intervalSecs ?? 0;
  if (secs >= 3600 && secs % 3600 === 0) return `Every ${secs / 3600}h`;
  if (secs >= 60 && secs % 60 === 0) return `Every ${secs / 60}m`;
  return `Every ${secs}s`;
}

function formatStamp(iso: string | null | undefined): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString([], {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

function LoopHistory({ loopId }: { loopId: string }) {
  const runsQuery = useQuery({
    queryKey: ["agent-loop-runs", loopId],
    queryFn: ({ signal }) => agentsApi.listLoopRuns(loopId, 10, signal),
    refetchInterval: 5000,
  });

  if (runsQuery.isPending) {
    return (
      <p className="mt-2 text-xs text-muted-foreground">
        Loading run history…
      </p>
    );
  }
  if (runsQuery.error) {
    return <ErrorNotice error={runsQuery.error} />;
  }
  const runs: AgentLoopRun[] = runsQuery.data?.items ?? [];
  if (runs.length === 0) {
    return (
      <p className="mt-2 text-xs text-muted-foreground">No runs recorded yet.</p>
    );
  }
  return (
    <div className="mt-2 flex flex-col gap-1.5 border-t border-border/70 pt-2">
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

export function AgentLoopsPanel({
  agentId,
  agents = [],
}: {
  agentId?: string;
  agents?: Agent[];
}) {
  const formId = useId();
  const [formOpen, setFormOpen] = useState(false);
  const [editingLoop, setEditingLoop] = useState<AgentLoop | null>(null);
  const [preset, setPreset] = useState<SchedulePreset>("daily_morning");
  const [timezone, setTimezone] = useState<"local" | "UTC">("local");
  const [quietIfEmpty, setQuietIfEmpty] = useState(false);
  const [busyLoopId, setBusyLoopId] = useState<string | null>(null);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [expandedHistoryId, setExpandedHistoryId] = useState<string | null>(
    null,
  );

  const client = useQueryClient();
  const loopsQuery = useQuery({
    queryKey: agentKeys.loops(agentId),
    queryFn: ({ signal }) => agentsApi.listLoops(agentId, signal),
    refetchInterval: 5000,
    refetchIntervalInBackground: false,
  });

  const invalidateLoops = async () => {
    await Promise.all([
      client.invalidateQueries({ queryKey: ["agent-loops"] }),
      client.invalidateQueries({ queryKey: ["agent-loop-runs"] }),
      client.invalidateQueries({ queryKey: agentKeys.all }),
    ]);
  };

  const openCreate = () => {
    setEditingLoop(null);
    setPreset("daily_morning");
    setTimezone("local");
    setQuietIfEmpty(false);
    setFormOpen(true);
  };

  const openEdit = (loop: AgentLoop) => {
    setEditingLoop(loop);
    setPreset(detectPreset(loop));
    setTimezone(loop.timezone === "UTC" ? "UTC" : "local");
    setQuietIfEmpty(Boolean(loop.quietIfEmpty));
    setFormOpen(true);
  };

  const saveMutation = useMutation({
    mutationFn: (form: FormData) => {
      const targetAgent = agentId ?? String(form.get("agentId") ?? "").trim();
      const name = String(form.get("name") ?? "").trim();
      const prompt = String(form.get("prompt") ?? "").trim();
      const modelTier = String(form.get("modelTier") ?? "").trim();
      const presetCron = PRESET_CRON[preset];
      const intervalRaw = parseFormattedNumber(form.get("intervalSecs")) ?? 300;
      const cronRaw = presetCron ?? String(form.get("cronExpr") ?? "").trim();
      const isCron = preset !== "interval";

      if (editingLoop) {
        return agentsApi.updateLoop(editingLoop.id, {
          name,
          prompt,
          intervalSecs: isCron ? null : intervalRaw,
          cronExpr: isCron ? cronRaw : null,
          modelTier: modelTier || null,
          timezone,
          quietIfEmpty,
        });
      }

      return agentsApi.createLoop({
        agentId: targetAgent,
        name,
        prompt,
        intervalSecs: isCron ? undefined : intervalRaw,
        cronExpr: isCron ? cronRaw : undefined,
        modelTier: modelTier || undefined,
        timezone,
        quietIfEmpty,
      });
    },
    onSuccess: async () => {
      setFormOpen(false);
      setEditingLoop(null);
      await invalidateLoops();
    },
  });

  const toggleMutation = useMutation({
    mutationFn: async (loop: AgentLoop) => {
      setBusyLoopId(loop.id);
      return agentsApi.updateLoop(loop.id, { enabled: !loop.enabled });
    },
    onSettled: () => setBusyLoopId(null),
    onSuccess: invalidateLoops,
  });

  const runMutation = useMutation({
    mutationFn: async (id: string) => {
      setBusyLoopId(id);
      return agentsApi.runLoop(id);
    },
    onSettled: () => setBusyLoopId(null),
    onSuccess: invalidateLoops,
  });

  const deleteMutation = useMutation({
    mutationFn: async (id: string) => {
      setBusyLoopId(id);
      return agentsApi.deleteLoop(id);
    },
    onSettled: () => {
      setBusyLoopId(null);
      setConfirmDeleteId(null);
    },
    onSuccess: invalidateLoops,
  });

  const loops = loopsQuery.data?.items ?? [];
  const availableAgents = agentId
    ? [{ id: agentId, name: agentId === "main" ? "Dino" : agentId }]
    : agents.map((a) => ({ id: a.id, name: a.name }));

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-sm font-semibold">Routines</h2>
          <p className="text-xs text-muted-foreground">
            Scheduled jobs dispatched into this bot&apos;s inbox when due.
          </p>
        </div>
        <Button
          type="button"
          size="sm"
          variant="outline"
          disabled={!agentId && availableAgents.length === 0}
          onClick={() => {
            if (formOpen) {
              setFormOpen(false);
              setEditingLoop(null);
            } else {
              openCreate();
            }
          }}
        >
          {formOpen ? "Close" : "New routine"}
        </Button>
      </div>

      {formOpen ? (
        <Card size="sm">
          <CardContent>
            <form
              key={editingLoop?.id ?? "new"}
              id={formId}
              className="flex flex-col gap-3"
              onSubmit={(event) => {
                event.preventDefault();
                saveMutation.mutate(new FormData(event.currentTarget));
              }}
            >
              <FieldGroup spacing="comfortable">
                {!agentId && !editingLoop ? (
                  <Field>
                    <FieldLabel htmlFor={`${formId}-agent`}>Bot</FieldLabel>
                    <select
                      id={`${formId}-agent`}
                      name="agentId"
                      required
                      className={selectClassName}
                      defaultValue={availableAgents[0]?.id ?? ""}
                    >
                      {availableAgents.map((a) => (
                        <option key={a.id} value={a.id}>
                          {a.name}
                        </option>
                      ))}
                    </select>
                  </Field>
                ) : null}
                <div
                  className={
                    agentId
                      ? "flex flex-col gap-2.5"
                      : "grid gap-3 sm:grid-cols-2"
                  }
                >
                  <Field className="min-w-0">
                    <FieldLabel htmlFor={`${formId}-name`}>
                      Routine name
                    </FieldLabel>
                    <Input
                      id={`${formId}-name`}
                      name="name"
                      required
                      defaultValue={editingLoop?.name ?? ""}
                      placeholder="Morning briefing"
                    />
                  </Field>
                  <Field className="min-w-0">
                    <FieldLabel htmlFor={`${formId}-tier`}>
                      Model tier
                    </FieldLabel>
                    <select
                      id={`${formId}-tier`}
                      name="modelTier"
                      className={selectClassName}
                      defaultValue={editingLoop?.modelTier ?? ""}
                    >
                      <option value="">Agent default</option>
                      <option value="fast">Fast</option>
                      <option value="balanced">Balanced</option>
                      <option value="deep">Deep</option>
                    </select>
                  </Field>
                </div>
                <div
                  className={
                    agentId
                      ? "flex flex-col gap-2.5"
                      : "grid gap-3 sm:grid-cols-2"
                  }
                >
                  <Field className="min-w-0">
                    <FieldLabel htmlFor={`${formId}-preset`}>
                      Cadence
                    </FieldLabel>
                    <select
                      id={`${formId}-preset`}
                      className={selectClassName}
                      value={preset}
                      onChange={(event) =>
                        setPreset(event.target.value as SchedulePreset)
                      }
                    >
                      <option value="hourly">Every hour</option>
                      <option value="daily_morning">Daily at 07:00</option>
                      <option value="weekdays_9am">Weekdays at 09:00</option>
                      <option value="weekly_friday">Weekly on Friday</option>
                      <option value="interval">Custom interval (s)</option>
                      <option value="cron">Custom cron</option>
                    </select>
                  </Field>
                  <Field className="min-w-0">
                    <FieldLabel htmlFor={`${formId}-tz`}>Timezone</FieldLabel>
                    <select
                      id={`${formId}-tz`}
                      className={selectClassName}
                      value={timezone}
                      onChange={(event) =>
                        setTimezone(
                          event.target.value === "UTC" ? "UTC" : "local",
                        )
                      }
                    >
                      <option value="local">Local time</option>
                      <option value="UTC">UTC</option>
                    </select>
                  </Field>
                </div>

                {preset === "interval" ? (
                  <Field>
                    <FieldLabel htmlFor={`${formId}-interval`}>
                      Interval (seconds)
                    </FieldLabel>
                    <NumberInput
                      id={`${formId}-interval`}
                      name="intervalSecs"
                      decimalScale={0}
                      allowNegative={false}
                      thousandSeparator=","
                      required
                      defaultValue={editingLoop?.intervalSecs ?? 300}
                    />
                  </Field>
                ) : preset === "cron" ? (
                  <Field>
                    <FieldLabel htmlFor={`${formId}-cron`}>
                      Cron expression ({timezone})
                    </FieldLabel>
                    <Input
                      id={`${formId}-cron`}
                      name="cronExpr"
                      required
                      defaultValue={editingLoop?.cronExpr ?? "0 * * * *"}
                      placeholder="0 * * * *"
                    />
                  </Field>
                ) : (
                  <p className="text-xs text-muted-foreground">
                    Schedule: <code>{PRESET_CRON[preset]}</code> ({timezone})
                  </p>
                )}

                <Field>
                  <FieldLabel htmlFor={`${formId}-prompt`}>Prompt</FieldLabel>
                  <Textarea
                    id={`${formId}-prompt`}
                    name="prompt"
                    required
                    rows={3}
                    defaultValue={editingLoop?.prompt ?? ""}
                    placeholder="Check unread work, summarize status, and raise blockers."
                  />
                </Field>

                <label className="flex items-center gap-2 text-xs text-muted-foreground">
                  <input
                    type="checkbox"
                    checked={quietIfEmpty}
                    onChange={(event) => setQuietIfEmpty(event.target.checked)}
                  />
                  Stay quiet if nothing new
                </label>
              </FieldGroup>
              <ErrorNotice error={saveMutation.error} />
              <div className="flex justify-end gap-2">
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  onClick={() => {
                    setFormOpen(false);
                    setEditingLoop(null);
                  }}
                >
                  Cancel
                </Button>
                <Button
                  type="submit"
                  size="sm"
                  disabled={saveMutation.isPending}
                >
                  {saveMutation.isPending
                    ? editingLoop
                      ? "Saving…"
                      : "Creating…"
                    : editingLoop
                      ? "Save changes"
                      : "Create routine"}
                </Button>
              </div>
            </form>
          </CardContent>
        </Card>
      ) : null}

      <ErrorNotice
        error={
          toggleMutation.error ?? runMutation.error ?? deleteMutation.error
        }
      />

      <AsyncContent
        pending={loopsQuery.isPending}
        error={loopsQuery.error}
        retry={loopsQuery.refetch}
      >
        {loops.length ? (
          <div className="flex flex-col gap-2">
            {loops.map((loop) => {
              const rowBusy = busyLoopId === loop.id;
              const historyOpen = expandedHistoryId === loop.id;
              const confirmingDelete = confirmDeleteId === loop.id;
              return (
                <Card key={loop.id} size="sm">
                  <CardContent>
                    <div className="flex flex-wrap items-start justify-between gap-3">
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-1.5">
                          <CardTitle>{loop.name}</CardTitle>
                          {!agentId ? (
                            <Badge variant="outline">
                              {loop.agentId === "main" ? "Dino" : loop.agentId}
                            </Badge>
                          ) : null}
                          <Badge variant="secondary">
                            {formatSchedule(loop)}
                          </Badge>
                          <Badge
                            variant={loop.enabled ? "positive" : "outline"}
                          >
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
                            {loop.lastRunAt
                              ? `Last: ${formatStamp(loop.lastRunAt)}`
                              : ""}
                            {loop.lastRunAt && loop.nextRunAt ? " · " : ""}
                            {loop.nextRunAt
                              ? `Next: ${formatStamp(loop.nextRunAt)}`
                              : ""}
                          </p>
                        )}
                        {loop.lastError ? (
                          <p className="mt-1 text-xs text-destructive">
                            {loop.lastError}
                          </p>
                        ) : null}
                      </div>
                      <div className="flex flex-wrap items-center gap-1">
                        <Button
                          type="button"
                          size="xs"
                          variant="outline"
                          disabled={rowBusy}
                          onClick={() => runMutation.mutate(loop.id)}
                        >
                          Run now
                        </Button>
                        <Button
                          type="button"
                          size="xs"
                          variant="ghost"
                          disabled={rowBusy}
                          onClick={() => openEdit(loop)}
                        >
                          Edit
                        </Button>
                        <Button
                          type="button"
                          size="xs"
                          variant="ghost"
                          disabled={rowBusy}
                          onClick={() => toggleMutation.mutate(loop)}
                        >
                          {loop.enabled ? "Disable" : "Enable"}
                        </Button>
                        <Button
                          type="button"
                          size="xs"
                          variant="ghost"
                          onClick={() =>
                            setExpandedHistoryId((cur) =>
                              cur === loop.id ? null : loop.id,
                            )
                          }
                        >
                          {historyOpen ? "Hide runs" : "Runs"}
                        </Button>
                        {!confirmingDelete ? (
                          <Button
                            type="button"
                            size="xs"
                            variant="ghost"
                            disabled={rowBusy}
                            onClick={() => setConfirmDeleteId(loop.id)}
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
                              onClick={() => deleteMutation.mutate(loop.id)}
                            >
                              Confirm
                            </Button>
                            <Button
                              type="button"
                              size="xs"
                              variant="ghost"
                              disabled={rowBusy}
                              onClick={() => setConfirmDeleteId(null)}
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
            })}
          </div>
        ) : (
          <EmptyState
            title="No routines yet"
            description="Add a routine to run scheduled checks or briefings automatically."
          />
        )}
      </AsyncContent>
    </div>
  );
}
