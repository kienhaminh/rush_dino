import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import { Checkbox } from "@/components/ui/checkbox";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { NumberInput } from "@/components/ui/number-input";
import { Textarea } from "@/components/ui/textarea";
import { ErrorNotice } from "@/components/AsyncContent";
import type { AgentLoop } from "./api";
import { FormSelect } from "./FormSelect";
import { PRESET_CRON, type SchedulePreset } from "./loopSchedule";

export function LoopFormCard({
  formId,
  agentId,
  availableAgents,
  editingLoop,
  preset,
  timezone,
  quietIfEmpty,
  pending,
  error,
  onPresetChange,
  onTimezoneChange,
  onQuietChange,
  onCancel,
  onSubmit,
}: {
  formId: string;
  agentId?: string;
  availableAgents: { id: string; name: string }[];
  editingLoop: AgentLoop | null;
  preset: SchedulePreset;
  timezone: "local" | "UTC";
  quietIfEmpty: boolean;
  pending: boolean;
  error: unknown;
  onPresetChange: (preset: SchedulePreset) => void;
  onTimezoneChange: (timezone: "local" | "UTC") => void;
  onQuietChange: (checked: boolean) => void;
  onCancel: () => void;
  onSubmit: (form: FormData) => void;
}) {
  return (
    <Card size="sm">
      <CardContent>
        <form
          key={editingLoop?.id ?? "new"}
          id={formId}
          className="flex flex-col gap-3"
          onSubmit={(event) => {
            event.preventDefault();
            onSubmit(new FormData(event.currentTarget));
          }}
        >
          <FieldGroup spacing="comfortable">
            {!agentId && !editingLoop ? (
              <Field>
                <FieldLabel htmlFor={`${formId}-agent`}>Bot</FieldLabel>
                <FormSelect
                  id={`${formId}-agent`}
                  name="agentId"
                  required
                  options={availableAgents.map((a) => ({
                    value: a.id,
                    label: a.name,
                  }))}
                  defaultValue={availableAgents[0]?.id ?? ""}
                />
              </Field>
            ) : null}
            <div
              className={
                agentId ? "flex flex-col gap-2.5" : "grid gap-3 sm:grid-cols-2"
              }
            >
              <Field className="min-w-0">
                <FieldLabel htmlFor={`${formId}-name`}>Routine name</FieldLabel>
                <Input
                  id={`${formId}-name`}
                  name="name"
                  required
                  defaultValue={editingLoop?.name ?? ""}
                  placeholder="Morning briefing"
                />
              </Field>
              <Field className="min-w-0">
                <FieldLabel htmlFor={`${formId}-tier`}>Model tier</FieldLabel>
                <FormSelect
                  id={`${formId}-tier`}
                  name="modelTier"
                  options={[
                    { value: "", label: "Agent default" },
                    { value: "fast", label: "Fast" },
                    { value: "balanced", label: "Balanced" },
                    { value: "deep", label: "Deep" },
                  ]}
                  defaultValue={editingLoop?.modelTier ?? ""}
                />
              </Field>
            </div>
            <div
              className={
                agentId ? "flex flex-col gap-2.5" : "grid gap-3 sm:grid-cols-2"
              }
            >
              <Field className="min-w-0">
                <FieldLabel htmlFor={`${formId}-preset`}>Cadence</FieldLabel>
                <FormSelect
                  id={`${formId}-preset`}
                  options={[
                    { value: "hourly", label: "Every hour" },
                    { value: "daily_morning", label: "Daily at 07:00" },
                    { value: "weekdays_9am", label: "Weekdays at 09:00" },
                    { value: "weekly_friday", label: "Weekly on Friday" },
                    { value: "interval", label: "Custom interval (s)" },
                    { value: "cron", label: "Custom cron" },
                  ]}
                  value={preset}
                  onValueChange={(value) =>
                    onPresetChange(value as SchedulePreset)
                  }
                />
              </Field>
              <Field className="min-w-0">
                <FieldLabel htmlFor={`${formId}-tz`}>Timezone</FieldLabel>
                <FormSelect
                  id={`${formId}-tz`}
                  options={[
                    { value: "local", label: "Local time" },
                    { value: "UTC", label: "UTC" },
                  ]}
                  value={timezone}
                  onValueChange={(value) =>
                    onTimezoneChange(value === "UTC" ? "UTC" : "local")
                  }
                />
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

            <Field orientation="horizontal">
              <Checkbox
                id={`${formId}-quiet`}
                checked={quietIfEmpty}
                onCheckedChange={(checked) => onQuietChange(checked)}
              />
              <FieldLabel htmlFor={`${formId}-quiet`}>
                Stay quiet if nothing new
              </FieldLabel>
            </Field>
          </FieldGroup>
          <ErrorNotice error={error} />
          <div className="flex justify-end gap-2">
            <Button
              type="button"
              size="sm"
              variant="outline"
              onClick={onCancel}
            >
              Cancel
            </Button>
            <Button type="submit" size="sm" disabled={pending}>
              {pending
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
  );
}
