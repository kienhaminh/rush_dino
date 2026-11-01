import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Modal } from "../../components/Modal";
import { ErrorNotice } from "../../components/AsyncContent";
import { cronApi, cronKeys } from "./api";
import {
  WEEKDAYS,
  describeSchedule,
  scheduleFromForm,
  type ScheduleForm,
} from "./automation-model";

type Option = { value: string; label: string };

const repeatOptions: Option[] = [
  { value: "every", label: "On an interval" },
  { value: "daily", label: "Every day" },
  { value: "weekly", label: "Every week" },
];

const unitOptions: Option[] = [
  { value: "minutes", label: "Minutes" },
  { value: "hours", label: "Hours" },
  { value: "days", label: "Days" },
];

const weekdayOptions: Option[] = WEEKDAYS.map((label, index) => ({
  value: String(index),
  label,
}));

function OptionSelect({
  id,
  label,
  options,
  value,
  onChange,
}: {
  id: string;
  label: string;
  options: Option[];
  value: string;
  onChange: (value: string) => void;
}) {
  return (
    <Select
      items={options}
      value={value}
      onValueChange={(next) => {
        if (next !== null) onChange(next);
      }}
    >
      <SelectTrigger id={id} className="w-full max-w-full" aria-label={label}>
        <SelectValue />
      </SelectTrigger>
      <SelectContent align="start" alignItemWithTrigger={false}>
        <SelectGroup>
          {options.map((option) => (
            <SelectItem key={option.value} value={option.value}>
              {option.label}
            </SelectItem>
          ))}
        </SelectGroup>
      </SelectContent>
    </Select>
  );
}

function localTimeZone(): string | undefined {
  return Intl.DateTimeFormat().resolvedOptions().timeZone || undefined;
}

/** Creates a Job: one prompt to Main on a schedule. */
export function AutomationEditor({ onClose }: { onClose: () => void }) {
  const client = useQueryClient();
  const [name, setName] = useState("");
  const [message, setMessage] = useState("");
  const [repeat, setRepeat] = useState<ScheduleForm["repeat"]>("daily");
  const [every, setEvery] = useState("1");
  const [unit, setUnit] = useState<"minutes" | "hours" | "days">("hours");
  const [time, setTime] = useState("09:00");
  const [weekday, setWeekday] = useState("1");

  const form: ScheduleForm =
    repeat === "every"
      ? { repeat, every, unit }
      : repeat === "weekly"
        ? { repeat, time, weekday }
        : { repeat, time };
  const schedule = scheduleFromForm(form);
  const ready = Boolean(name.trim() && message.trim() && schedule);

  const create = useMutation({
    mutationFn: () =>
      cronApi.create({
        name: name.trim(),
        schedule: schedule!,
        target: { kind: "agent_turn", message: message.trim() },
        timezone: localTimeZone(),
      }),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: cronKeys.all });
      onClose();
    },
  });

  return (
    <Modal
      title="New automation"
      busy={create.isPending}
      onClose={onClose}
      footer={
        <div className="flex justify-end gap-2">
          <Button
            type="button"
            variant="outline"
            disabled={create.isPending}
            onClick={onClose}
          >
            Cancel
          </Button>
          <Button
            type="submit"
            form="automation-editor"
            disabled={!ready || create.isPending}
          >
            {create.isPending ? "Creating…" : "Create automation"}
          </Button>
        </div>
      }
    >
      <form
        id="automation-editor"
        onSubmit={(event) => {
          event.preventDefault();
          if (ready) create.mutate();
        }}
      >
        <FieldGroup>
          <ErrorNotice error={create.error} />
          <Field>
            <FieldLabel htmlFor="automation-name">Name</FieldLabel>
            <Input
              id="automation-name"
              autoFocus
              value={name}
              onChange={(event) => setName(event.target.value)}
              placeholder="Morning release digest"
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="automation-message">Prompt</FieldLabel>
            <Textarea
              id="automation-message"
              value={message}
              onChange={(event) => setMessage(event.target.value)}
              placeholder="Summarise yesterday's merged changes."
            />
            <FieldDescription>
              Dino runs this prompt in Main on each run and reports the result.
            </FieldDescription>
          </Field>
          <Field>
            <FieldLabel htmlFor="automation-repeat">Repeat</FieldLabel>
            <OptionSelect
              id="automation-repeat"
              label="Repeat"
              options={repeatOptions}
              value={repeat}
              onChange={(value) => setRepeat(value as ScheduleForm["repeat"])}
            />
          </Field>
          {repeat === "every" ? (
            <div className="grid grid-cols-2 gap-3">
              <Field>
                <FieldLabel htmlFor="automation-every">Every</FieldLabel>
                <Input
                  id="automation-every"
                  inputMode="numeric"
                  value={every}
                  onChange={(event) => setEvery(event.target.value)}
                />
              </Field>
              <Field>
                <FieldLabel htmlFor="automation-unit">Unit</FieldLabel>
                <OptionSelect
                  id="automation-unit"
                  label="Unit"
                  options={unitOptions}
                  value={unit}
                  onChange={(value) => setUnit(value as typeof unit)}
                />
              </Field>
            </div>
          ) : (
            <div className="grid grid-cols-2 gap-3">
              {repeat === "weekly" ? (
                <Field>
                  <FieldLabel htmlFor="automation-weekday">Day</FieldLabel>
                  <OptionSelect
                    id="automation-weekday"
                    label="Day"
                    options={weekdayOptions}
                    value={weekday}
                    onChange={setWeekday}
                  />
                </Field>
              ) : null}
              <Field>
                <FieldLabel htmlFor="automation-time">Time</FieldLabel>
                <Input
                  id="automation-time"
                  type="time"
                  value={time}
                  onChange={(event) => setTime(event.target.value)}
                />
              </Field>
            </div>
          )}
          <FieldDescription aria-live="polite">
            {schedule
              ? `${describeSchedule(schedule)} in your time zone.`
              : "Enter a whole number of at least 1, or a time."}
          </FieldDescription>
        </FieldGroup>
      </form>
    </Modal>
  );
}
