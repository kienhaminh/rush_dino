import { useId, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AsyncContent, ErrorNotice } from "@/components/AsyncContent";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { NumberInput } from "@/components/ui/number-input";
import {
  Field,
  FieldContent,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import { SettingsGroup } from "../SettingsGroup";
import {
  settingsApi,
  settingsKeys,
  type AutoCompactionConfig,
  type AgentCompactionConfig,
} from "../api";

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
    <SettingsGroup
      title="Automatic compaction"
      description="Summarize older session context across the system without deleting chat history. Changes apply on the next agent turn or idle check."
    >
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
          <div className="flex min-h-14 min-w-0 items-center justify-between gap-4 py-3 max-md:gap-3">
            <p className="mt-0.5 max-w-[470px] text-xs text-muted-foreground">
              Auto compaction settings are unavailable. Refresh to try again.
            </p>
          </div>
        )}
      </AsyncContent>
    </SettingsGroup>
  );
}

function NumberRow({
  id,
  label,
  help,
  ...input
}: {
  id: string;
  label: string;
  help: string;
  name: string;
  value: string;
  onValueChange: (values: { value: string }) => void;
}) {
  return (
    <Field density="compact-row" orientation="horizontal">
      <FieldContent>
        <FieldLabel htmlFor={id}>{label}</FieldLabel>
        <FieldDescription id={`${id}-help`}>{help}</FieldDescription>
      </FieldContent>
      <NumberInput
        className="w-28 shrink-0 sm:w-36"
        density="compact"
        align="end"
        id={id}
        decimalScale={0}
        allowNegative={false}
        thousandSeparator=","
        required
        aria-describedby={`${id}-help`}
        {...input}
      />
    </Field>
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
      <fieldset disabled={mutation.isPending} className="min-w-0">
        <FieldGroup spacing="none">
          <NumberRow
            id={`${id}-running`}
            label="Running context threshold (%)"
            help="Compact a running agent when usage exceeds this share of its context window."
            name="runningThreshold"
            value={values.runningThreshold}
            onValueChange={({ value }) => change({ runningThreshold: value })}
          />
          <NumberRow
            id={`${id}-retention`}
            label="Retained recent context (%)"
            help="Keep this share of recent context plus a summary (1–95%, below the running threshold). Running compaction uses the context window; idle and manual compaction use current history capped by the window."
            name="retention"
            value={values.retention}
            onValueChange={({ value }) => change({ retention: value })}
          />
          <Field density="compact-row" orientation="horizontal">
            <FieldContent>
              <FieldLabel htmlFor={`${id}-enabled`}>
                Auto compact idle sessions
              </FieldLabel>
            </FieldContent>
            <Switch
              id={`${id}-enabled`}
              checked={values.enabled}
              onCheckedChange={(enabled) => change({ enabled })}
            />
          </Field>
          <NumberRow
            id={`${id}-idle`}
            label="Inactivity (minutes)"
            help="1–10,080 minutes (up to 7 days)."
            name="idleMinutes"
            value={values.idleMinutes}
            onValueChange={({ value }) => change({ idleMinutes: value })}
          />
          <NumberRow
            id={`${id}-threshold`}
            label="Context threshold (%)"
            help="0 means no minimum: compact after inactivity regardless of usage. Otherwise, compact when usage exceeds this value (1–99%)."
            name="contextThreshold"
            value={values.contextThreshold}
            onValueChange={({ value }) => change({ contextThreshold: value })}
          />
        </FieldGroup>
      </fieldset>
      <ErrorNotice error={mutation.error} />
      <div className="flex flex-wrap items-center justify-end gap-3 py-3">
        {mutation.isSuccess && (
          <p role="status" className="m-0 text-sm text-muted-foreground">
            Saved
          </p>
        )}
        <Button
          type="submit"
          variant="secondary"
          disabled={!valid || !dirty || mutation.isPending}
        >
          {mutation.isPending ? "Saving…" : "Save changes"}
        </Button>
      </div>
    </form>
  );
}
