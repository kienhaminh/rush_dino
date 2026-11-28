import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import {
  Field,
  FieldContent,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import { NumberInput } from "@/components/ui/number-input";
import { parseFormattedNumber } from "@/lib/numberFormat";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { ErrorNotice } from "@/components/AsyncContent";
import { settingsApi, settingsKeys } from "../api";
import type { Config } from "../api";
import { useDeveloperMode } from "@/lib/developerMode";

const logLevels = [
  { value: "error", label: "Error" },
  { value: "warn", label: "Warning" },
  { value: "info", label: "Info" },
  { value: "debug", label: "Debug" },
  { value: "trace", label: "Trace" },
];

export function SettingsForm({ config }: { config: Config }) {
  const client = useQueryClient();
  const developerMode = useDeveloperMode();
  const editRevisionRef = useRef(0);
  const submissionRef = useRef(0);
  const [editRevision, setEditRevision] = useState(0);
  const [savedRevision, setSavedRevision] = useState<number | null>(null);
  const [allowOverBudget, setAllowOverBudget] = useState(
    Boolean(config.limits.allow_over_budget),
  );
  const mutation = useMutation({
    mutationFn: ({
      form,
    }: {
      form: FormData;
      revision: number;
      submission: number;
    }) => {
      return settingsApi.saveConfig({
        // Log level is a Developer mode field; when hidden it keeps its value.
        log_level: String(form.get("log_level") ?? config.log_level),
        limits: {
          consecutive_failures_before_pause:
            parseFormattedNumber(form.get("failureLimit")) ?? NaN,
          daily_budget_usd: parseFormattedNumber(form.get("dailyBudgetUsd")),
          weekly_budget_usd: parseFormattedNumber(form.get("weeklyBudgetUsd")),
          allow_over_budget: allowOverBudget,
        },
      });
    },
    onSuccess: (updated, submission) => {
      client.setQueryData(settingsKeys.config, updated);
      if (
        submission.revision === editRevisionRef.current &&
        submission.submission === submissionRef.current
      ) {
        setSavedRevision(submission.revision);
      }
    },
  });
  const markEdited = () => {
    const nextRevision = editRevisionRef.current + 1;
    editRevisionRef.current = nextRevision;
    setEditRevision(nextRevision);
    setSavedRevision(null);
  };
  return (
    <form
      className="flex flex-col gap-0"
      aria-label="Runtime settings"
      onSubmit={(event) => {
        event.preventDefault();
        setSavedRevision(null);
        mutation.mutate({
          form: new FormData(event.currentTarget),
          revision: editRevisionRef.current,
          submission: ++submissionRef.current,
        });
      }}
      onChange={markEdited}
    >
      <FieldGroup spacing="none">
        <Field density="compact-row" orientation="horizontal">
          <FieldContent>
            <FieldLabel htmlFor="settings-failure-limit">
              Failures before auto-pause
            </FieldLabel>
          </FieldContent>
          <NumberInput
            className="w-28 shrink-0 sm:w-36"
            density="compact"
            align="end"
            id="settings-failure-limit"
            name="failureLimit"
            decimalScale={0}
            allowNegative={false}
            thousandSeparator=","
            required
            defaultValue={config.limits.consecutive_failures_before_pause}
          />
        </Field>
        <Field density="compact-row" orientation="horizontal">
          <FieldContent>
            <FieldLabel htmlFor="settings-daily-budget">
              Daily spend cap (USD)
            </FieldLabel>
            <FieldDescription>
              Leave blank for unlimited daily spend.
            </FieldDescription>
          </FieldContent>
          <NumberInput
            className="w-28 shrink-0 sm:w-36"
            density="compact"
            align="end"
            id="settings-daily-budget"
            name="dailyBudgetUsd"
            prefix="$"
            decimalScale={2}
            allowNegative={false}
            thousandSeparator=","
            placeholder="Unlimited"
            defaultValue={config.limits.daily_budget_usd ?? ""}
          />
        </Field>
        <Field density="compact-row" orientation="horizontal">
          <FieldContent>
            <FieldLabel htmlFor="settings-weekly-budget">
              Weekly spend cap (USD)
            </FieldLabel>
            <FieldDescription>
              Rolling 7-day cap; alerts in Attention at 80%.
            </FieldDescription>
          </FieldContent>
          <NumberInput
            className="w-28 shrink-0 sm:w-36"
            density="compact"
            align="end"
            id="settings-weekly-budget"
            name="weeklyBudgetUsd"
            prefix="$"
            decimalScale={2}
            allowNegative={false}
            thousandSeparator=","
            placeholder="Unlimited"
            defaultValue={config.limits.weekly_budget_usd ?? ""}
          />
        </Field>
        <Field density="compact-row" orientation="horizontal">
          <FieldContent>
            <FieldLabel htmlFor="settings-allow-over-budget">
              Continue running over budget
            </FieldLabel>
            <FieldDescription>
              Log a warning instead of pausing new runs and routines when a cap
              is reached.
            </FieldDescription>
          </FieldContent>
          <Switch
            id="settings-allow-over-budget"
            checked={allowOverBudget}
            onCheckedChange={(checked) => {
              setAllowOverBudget(Boolean(checked));
              markEdited();
            }}
          />
        </Field>
        {developerMode && (
          <Field density="compact-row" orientation="horizontal">
            <FieldContent>
              <FieldLabel htmlFor="settings-log-level">Log level</FieldLabel>
            </FieldContent>
            <Select
              items={logLevels}
              name="log_level"
              defaultValue={config.log_level}
              onValueChange={markEdited}
            >
              <SelectTrigger
                className="w-28 shrink-0 sm:w-36"
                size="sm"
                id="settings-log-level"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="start" alignItemWithTrigger={false}>
                <SelectGroup>
                  {logLevels.map(({ value, label }) => (
                    <SelectItem key={value} value={value}>
                      {label}
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
          </Field>
        )}
      </FieldGroup>
      <ErrorNotice error={mutation.error} />
      <div className="flex flex-wrap items-center justify-end gap-3 py-3">
        {savedRevision === editRevision ? (
          <p className="m-0 text-sm text-muted-foreground" role="status">
            Settings saved.
          </p>
        ) : null}
        <Button type="submit" disabled={mutation.isPending}>
          {mutation.isPending ? "Saving…" : "Save settings"}
        </Button>
      </div>
    </form>
  );
}
