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
import { Textarea } from "@/components/ui/textarea";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "../../components/AsyncContent";
import { agentsApi, agentKeys } from "./api";
import type { Agent, AgentLoop } from "./api";

const selectClassName =
  "h-8 w-full rounded-md border border-input bg-transparent px-2.5 text-sm outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50";

function formatSchedule(loop: AgentLoop): string {
  if (loop.cronExpr) return `Cron: ${loop.cronExpr}`;
  const secs = loop.intervalSecs ?? 0;
  if (secs >= 3600 && secs % 3600 === 0) return `Every ${secs / 3600}h`;
  if (secs >= 60 && secs % 60 === 0) return `Every ${secs / 60}m`;
  return `Every ${secs}s`;
}

export function AgentLoopsPanel({
  agentId,
  agents = [],
}: {
  agentId?: string;
  agents?: Agent[];
}) {
  const formId = useId();
  const [creating, setCreating] = useState(false);
  const [scheduleMode, setScheduleMode] = useState<"interval" | "cron">(
    "interval",
  );
  const client = useQueryClient();
  const loopsQuery = useQuery({
    queryKey: agentKeys.loops(agentId),
    queryFn: ({ signal }) => agentsApi.listLoops(agentId, signal),
  });

  const invalidateLoops = async () => {
    await client.invalidateQueries({ queryKey: ["agent-loops"] });
    await client.invalidateQueries({ queryKey: agentKeys.all });
  };

  const createMutation = useMutation({
    mutationFn: (form: FormData) => {
      const targetAgent = agentId ?? String(form.get("agentId") ?? "").trim();
      const name = String(form.get("name") ?? "").trim();
      const prompt = String(form.get("prompt") ?? "").trim();
      const modelTier = String(form.get("modelTier") ?? "").trim();
      const intervalRaw = Number(form.get("intervalSecs") ?? 300);
      const cronRaw = String(form.get("cronExpr") ?? "").trim();
      return agentsApi.createLoop({
        agentId: targetAgent,
        name,
        prompt,
        intervalSecs: scheduleMode === "interval" ? intervalRaw : undefined,
        cronExpr: scheduleMode === "cron" ? cronRaw : undefined,
        modelTier: modelTier || undefined,
      });
    },
    onSuccess: async () => {
      setCreating(false);
      await invalidateLoops();
    },
  });

  const toggleMutation = useMutation({
    mutationFn: (loop: AgentLoop) =>
      agentsApi.updateLoop(loop.id, { enabled: !loop.enabled }),
    onSuccess: invalidateLoops,
  });

  const runMutation = useMutation({
    mutationFn: (id: string) => agentsApi.runLoop(id),
    onSuccess: invalidateLoops,
  });

  const deleteMutation = useMutation({
    mutationFn: (id: string) => agentsApi.deleteLoop(id),
    onSuccess: invalidateLoops,
  });

  const loops = loopsQuery.data?.items ?? [];
  const availableAgents = agentId
    ? [{ id: agentId, name: agentId }]
    : agents.map((a) => ({ id: a.id, name: a.name }));

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="text-sm font-semibold">Recurring loops</h2>
          <p className="text-xs text-muted-foreground">
            Scheduled prompts dispatched into teammate inboxes when due,
            respecting auto-pause.
          </p>
        </div>
        <Button
          type="button"
          size="sm"
          variant="outline"
          disabled={!agentId && availableAgents.length === 0}
          onClick={() => setCreating((value) => !value)}
        >
          {creating ? "Close" : "New loop"}
        </Button>
      </div>

      {creating ? (
        <Card size="sm">
          <CardContent>
            <form
              id={formId}
              className="flex flex-col gap-3"
              onSubmit={(event) => {
                event.preventDefault();
                createMutation.mutate(new FormData(event.currentTarget));
              }}
            >
            <FieldGroup spacing="comfortable">
              {!agentId ? (
                <Field>
                  <FieldLabel htmlFor={`${formId}-agent`}>Teammate</FieldLabel>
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
              <div className="grid gap-3 sm:grid-cols-2">
                <Field>
                  <FieldLabel htmlFor={`${formId}-name`}>Loop name</FieldLabel>
                  <Input
                    id={`${formId}-name`}
                    name="name"
                    required
                    placeholder="Hourly inbox check"
                  />
                </Field>
                <Field>
                  <FieldLabel htmlFor={`${formId}-tier`}>Model tier</FieldLabel>
                  <select
                    id={`${formId}-tier`}
                    name="modelTier"
                    className={selectClassName}
                    defaultValue=""
                  >
                    <option value="">Agent default</option>
                    <option value="fast">Fast</option>
                    <option value="balanced">Balanced</option>
                    <option value="deep">Deep</option>
                  </select>
                </Field>
              </div>
              <div className="grid gap-3 sm:grid-cols-2">
                <Field>
                  <FieldLabel htmlFor={`${formId}-mode`}>Schedule</FieldLabel>
                  <select
                    id={`${formId}-mode`}
                    className={selectClassName}
                    value={scheduleMode}
                    onChange={(event) =>
                      setScheduleMode(
                        event.target.value as "interval" | "cron",
                      )
                    }
                  >
                    <option value="interval">Interval (seconds)</option>
                    <option value="cron">Cron (5-field UTC)</option>
                  </select>
                </Field>
                {scheduleMode === "interval" ? (
                  <Field>
                    <FieldLabel htmlFor={`${formId}-interval`}>
                      Interval (seconds)
                    </FieldLabel>
                    <Input
                      id={`${formId}-interval`}
                      name="intervalSecs"
                      type="number"
                      min={1}
                      required
                      defaultValue={300}
                    />
                  </Field>
                ) : (
                  <Field>
                    <FieldLabel htmlFor={`${formId}-cron`}>
                      Cron expression (UTC)
                    </FieldLabel>
                    <Input
                      id={`${formId}-cron`}
                      name="cronExpr"
                      required
                      placeholder="0 * * * *"
                    />
                  </Field>
                )}
              </div>
              <Field>
                <FieldLabel htmlFor={`${formId}-prompt`}>Prompt</FieldLabel>
                <Textarea
                  id={`${formId}-prompt`}
                  name="prompt"
                  required
                  rows={3}
                  placeholder="Review recent workspace logs and report anomalies."
                />
              </Field>
            </FieldGroup>
            <ErrorNotice error={createMutation.error} />
            <div className="flex justify-end gap-2">
              <Button
                type="button"
                size="sm"
                variant="outline"
                onClick={() => setCreating(false)}
              >
                Cancel
              </Button>
              <Button
                type="submit"
                size="sm"
                disabled={createMutation.isPending}
              >
                {createMutation.isPending ? "Creating…" : "Create loop"}
              </Button>
            </div>
          </form>
          </CardContent>
        </Card>
      ) : null}

      <ErrorNotice
        error={toggleMutation.error ?? runMutation.error ?? deleteMutation.error}
      />

      <AsyncContent
        pending={loopsQuery.isPending}
        error={loopsQuery.error}
        retry={loopsQuery.refetch}
      >
        {loops.length ? (
          <div className="flex flex-col gap-2">
            {loops.map((loop) => (
              <Card key={loop.id} size="sm">
                <CardContent>
                  <div className="flex flex-wrap items-start justify-between gap-3">
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <CardTitle>{loop.name}</CardTitle>
                        {!agentId ? (
                          <Badge variant="outline">{loop.agentId}</Badge>
                        ) : null}
                        <Badge variant="secondary">
                          {formatSchedule(loop)}
                        </Badge>
                        <Badge variant={loop.enabled ? "positive" : "outline"}>
                          {loop.enabled ? "Enabled" : "Disabled"}
                        </Badge>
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
                      {loop.lastError ? (
                        <p className="mt-1 text-xs text-destructive">
                          {loop.lastError}
                        </p>
                      ) : null}
                    </div>
                    <div className="flex flex-wrap items-center gap-1.5">
                      <Button
                        type="button"
                        size="sm"
                        variant="outline"
                        disabled={runMutation.isPending}
                        onClick={() => runMutation.mutate(loop.id)}
                      >
                        Run now
                      </Button>
                      <Button
                        type="button"
                        size="sm"
                        variant="ghost"
                        disabled={toggleMutation.isPending}
                        onClick={() => toggleMutation.mutate(loop)}
                      >
                        {loop.enabled ? "Disable" : "Enable"}
                      </Button>
                      <Button
                        type="button"
                        size="sm"
                        variant="ghost"
                        disabled={deleteMutation.isPending}
                        onClick={() => deleteMutation.mutate(loop.id)}
                      >
                        Delete
                      </Button>
                    </div>
                  </div>
                </CardContent>
              </Card>
            ))}
          </div>
        ) : (
          <EmptyState
            title="No recurring loops"
            description="Add a recurring loop to dispatch periodic tasks into a teammate inbox."
          />
        )}
      </AsyncContent>
    </div>
  );
}
