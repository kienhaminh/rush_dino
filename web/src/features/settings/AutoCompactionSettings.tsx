import { useId, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AsyncContent, ErrorNotice } from "@/components/AsyncContent";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { NumberInput } from "@/components/ui/number-input";
import { Label } from "@/components/ui/label";
import {
  Card,
  CardHeader,
  CardTitle,
  CardDescription,
  CardContent,
} from "@/components/ui/card";
import {
  settingsApi,
  settingsKeys,
  type AutoCompactionConfig,
  type AgentCompactionConfig,
} from "./api";

type Draft = {
  enabled: boolean;
  idleMinutes: string;
  contextThreshold: string;
  runningThreshold: string;
  retention: string;
};

export function AutoCompactionSettings() {
  const config = useQuery({
    queryKey: settingsKeys.config,
    queryFn: ({ signal }) => settingsApi.config(signal),
  });
  return (
    <Card>
      <CardHeader>
        <CardTitle>Automatic compaction</CardTitle>
        <CardDescription>
          Summarize older session context across the system without deleting
          chat history. Changes apply on the next agent turn or idle check.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <AsyncContent
          pending={config.isPending}
          error={config.error}
          retry={config.refetch}
        >
          {config.data?.auto_compaction && config.data.compaction ? (
            <CompactionForm
              config={config.data.auto_compaction}
              compaction={config.data.compaction}
            />
          ) : (
            <p className="text-sm text-muted-foreground">
              Auto compaction settings are unavailable. Refresh to try again.
            </p>
          )}
        </AsyncContent>
      </CardContent>
    </Card>
  );
}
function CompactionForm({
  config,
  compaction,
}: {
  config: AutoCompactionConfig;
  compaction: AgentCompactionConfig;
}) {
  const id = useId();
  const client = useQueryClient();
  const [draft, setDraft] = useState<Draft | null>(null);
  const saved = {
    enabled: config.enabled,
    idleMinutes: String(config.idle_minutes),
    contextThreshold: String(config.context_threshold_percent),
    runningThreshold: String(Number((compaction.threshold * 100).toFixed(6))),
    retention: String(Number((compaction.keep_recent * 100).toFixed(6))),
  };
  const values = draft ?? saved;
  const minutes = Number(values.idleMinutes),
    percent = Number(values.contextThreshold),
    running = Number(values.runningThreshold),
    retention = Number(values.retention);
  const valid =
    Number.isInteger(minutes) &&
    minutes >= 1 &&
    minutes <= 10080 &&
    Number.isInteger(percent) &&
    values.contextThreshold !== "" &&
    percent >= 0 &&
    percent <= 99 &&
    Number.isInteger(running) &&
    running >= 1 &&
    running <= 99 &&
    Number.isInteger(retention) &&
    retention >= 1 &&
    retention <= 95 &&
    retention < running;
  const dirty = JSON.stringify(values) !== JSON.stringify(saved);
  const mutation = useMutation({
    mutationFn: settingsApi.saveAutoCompaction,
    onSuccess: (updated) => {
      client.setQueryData(settingsKeys.config, updated);
      setDraft(null);
    },
  });
  const change = (patch: Partial<Draft>) => {
    setDraft({ ...values, ...patch });
    mutation.reset();
  };
  return (
    <form
      aria-label="System auto compaction"
      className="flex flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        if (!valid || !dirty || mutation.isPending) return;
        mutation.mutate({
          auto_compaction: {
            enabled: values.enabled,
            idle_minutes: minutes,
            context_threshold_percent: percent,
          },
          compaction: {
            threshold: running / 100,
            keep_recent: retention / 100,
          },
        });
      }}
    >
      <fieldset
        disabled={mutation.isPending}
        className="flex min-w-0 flex-col gap-4"
      >
        <div className="grid gap-4 sm:grid-cols-2">
          <div className="flex flex-col gap-2">
            <Label htmlFor={`${id}-running`}>
              Running context threshold (%)
            </Label>
            <NumberInput
              id={`${id}-running`}
              name="runningThreshold"
              decimalScale={0}
              allowNegative={false}
              thousandSeparator=","
              required
              value={values.runningThreshold}
              onValueChange={({ value }) => change({ runningThreshold: value })}
              aria-describedby={`${id}-running-help`}
            />
            <p
              id={`${id}-running-help`}
              className="text-xs text-muted-foreground"
            >
              Compact a running agent when usage exceeds this share of its
              context window.
            </p>
          </div>
          <div className="flex flex-col gap-2">
            <Label htmlFor={`${id}-retention`}>
              Retained recent context (%)
            </Label>
            <NumberInput
              id={`${id}-retention`}
              name="retention"
              decimalScale={0}
              allowNegative={false}
              thousandSeparator=","
              required
              value={values.retention}
              onValueChange={({ value }) => change({ retention: value })}
              aria-describedby={`${id}-retention-help`}
            />
            <p
              id={`${id}-retention-help`}
              className="text-xs text-muted-foreground"
            >
              Keep this share of recent context plus a summary (1–95%, below the
              running threshold). Running compaction uses the context window;
              idle and manual compaction use current history capped by the
              window.
            </p>
          </div>
        </div>
        <div className="flex items-center gap-3">
          <Checkbox
            id={`${id}-enabled`}
            checked={values.enabled}
            onCheckedChange={(enabled) => change({ enabled })}
          />
          <Label htmlFor={`${id}-enabled`}>Auto compact idle sessions</Label>
        </div>
        <div className="grid gap-4 sm:grid-cols-2">
          <div className="flex flex-col gap-2">
            <Label htmlFor={`${id}-idle`}>Inactivity (minutes)</Label>
            <NumberInput
              id={`${id}-idle`}
              name="idleMinutes"
              decimalScale={0}
              allowNegative={false}
              thousandSeparator=","
              required
              value={values.idleMinutes}
              onValueChange={({ value }) => change({ idleMinutes: value })}
              aria-describedby={`${id}-idle-help`}
            />
            <p id={`${id}-idle-help`} className="text-xs text-muted-foreground">
              1–10,080 minutes (up to 7 days).
            </p>
          </div>
          <div className="flex flex-col gap-2">
            <Label htmlFor={`${id}-threshold`}>Context threshold (%)</Label>
            <NumberInput
              id={`${id}-threshold`}
              name="contextThreshold"
              decimalScale={0}
              allowNegative={false}
              thousandSeparator=","
              required
              value={values.contextThreshold}
              onValueChange={({ value }) => change({ contextThreshold: value })}
              aria-describedby={`${id}-threshold-help`}
            />
            <p
              id={`${id}-threshold-help`}
              className="text-xs text-muted-foreground"
            >
              0 means no minimum: compact after inactivity regardless of usage.
              Otherwise, compact when usage exceeds this value (1–99%).
            </p>
          </div>
        </div>
      </fieldset>
      <ErrorNotice error={mutation.error} />
      <div className="flex items-center gap-3">
        <Button
          type="submit"
          size="sm"
          disabled={!valid || !dirty || mutation.isPending}
        >
          {mutation.isPending ? "Saving…" : "Save changes"}
        </Button>
        {mutation.isSuccess && (
          <p role="status" className="text-sm text-muted-foreground">
            Saved
          </p>
        )}
      </div>
    </form>
  );
}
