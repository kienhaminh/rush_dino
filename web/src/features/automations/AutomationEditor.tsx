import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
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
import { projectKeys, projectsApi } from "../projects/api";
import { processKeys, processesApi } from "../processes/api";
import {
  WEEKDAYS,
  describeSchedule,
  scheduleFromForm,
  type ScheduleForm,
} from "./automation-model";

type Option = { value: string; label: string };

const targetOptions: Option[] = [
  { value: "agent_turn", label: "Agent prompt" },
  { value: "task", label: "Task" },
];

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
  placeholder,
}: {
  id: string;
  label: string;
  options: Option[];
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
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
        <SelectValue placeholder={placeholder} />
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

export function AutomationEditor({ onClose }: { onClose: () => void }) {
  const client = useQueryClient();
  const [name, setName] = useState("");
  const [message, setMessage] = useState("");
  const [targetKind, setTargetKind] = useState<"agent_turn" | "task">(
    "agent_turn",
  );
  const [projectId, setProjectId] = useState("");
  const [workflowId, setWorkflowId] = useState("");
  const [title, setTitle] = useState("");
  const [request, setRequest] = useState("");
  const [criteria, setCriteria] = useState("");
  const [repeat, setRepeat] = useState<ScheduleForm["repeat"]>("daily");
  const [every, setEvery] = useState("1");
  const [unit, setUnit] = useState<"minutes" | "hours" | "days">("hours");
  const [time, setTime] = useState("09:00");
  const [weekday, setWeekday] = useState("1");

  const projects = useQuery({
    queryKey: projectKeys.all,
    queryFn: ({ signal }) => projectsApi.list(signal),
    enabled: targetKind === "task",
  });
  const processes = useQuery({
    queryKey: processKeys.all,
    queryFn: ({ signal }) => processesApi.list(signal),
    enabled: targetKind === "task",
  });
  const projectOptions = (projects.data?.items ?? [])
    .filter((project) => project.path)
    .map((project) => ({ value: project.id, label: project.name }));
  const workflowOptions = (processes.data?.items ?? [])
    .filter(
      (process) =>
        process.enabled && process.mode && process.reviewState === "approved",
    )
    .map((process) => ({ value: process.id, label: process.name }));
  const criteriaItems = criteria
    .split("\n")
    .map((item) => item.trim())
    .filter(Boolean);
  const bytes = (value: string) => new TextEncoder().encode(value).length;
  const titleTooLong = bytes(title.trim()) > 128;
  const requestTooLong = bytes(request.trim()) > 8192;
  const criteriaTooLong =
    criteriaItems.length > 32 ||
    criteriaItems.some((item) => bytes(item) > 4096);
  const taskReady =
    !projects.isError &&
    !processes.isError &&
    projectOptions.some((option) => option.value === projectId) &&
    workflowOptions.some((option) => option.value === workflowId) &&
    Boolean(title.trim() && request.trim()) &&
    !titleTooLong &&
    !requestTooLong &&
    criteriaItems.length > 0 &&
    !criteriaTooLong;

  const form: ScheduleForm =
    repeat === "every"
      ? { repeat, every, unit }
      : repeat === "weekly"
        ? { repeat, time, weekday }
        : { repeat, time };
  const schedule = scheduleFromForm(form);
  const ready = Boolean(
    name.trim() &&
    schedule &&
    (targetKind === "task" ? taskReady : message.trim()),
  );

  const create = useMutation({
    mutationFn: () =>
      cronApi.create({
        name: name.trim(),
        schedule: schedule!,
        target:
          targetKind === "task"
            ? {
                kind: "task",
                project_id: projectId,
                title: title.trim(),
                request: request.trim(),
                criteria: criteriaItems,
                workflow_id: workflowId,
              }
            : { kind: "agent_turn", message: message.trim() },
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
            <FieldLabel htmlFor="automation-target">Action</FieldLabel>
            <OptionSelect
              id="automation-target"
              label="Action"
              options={targetOptions}
              value={targetKind}
              onChange={(value) => setTargetKind(value as typeof targetKind)}
            />
          </Field>
          {targetKind === "agent_turn" ? (
            <Field>
              <FieldLabel htmlFor="automation-message">Prompt</FieldLabel>
              <Textarea
                id="automation-message"
                value={message}
                onChange={(event) => setMessage(event.target.value)}
                placeholder="Summarise yesterday's merged changes."
              />
              <FieldDescription>
                Dino runs this prompt in Main on each run and reports the
                result.
              </FieldDescription>
            </Field>
          ) : (
            <>
              <Field>
                <FieldLabel htmlFor="automation-project">Project</FieldLabel>
                {projects.isLoading ? (
                  <FieldDescription role="status">
                    Loading projects…
                  </FieldDescription>
                ) : projects.isError ? (
                  <>
                    <ErrorNotice error={projects.error} />
                    <Button
                      type="button"
                      variant="outline"
                      onClick={() => void projects.refetch()}
                    >
                      Retry projects
                    </Button>
                  </>
                ) : projectOptions.length === 0 ? (
                  <FieldDescription>
                    No projects with a workspace. Add a workspace to a project
                    first.
                  </FieldDescription>
                ) : (
                  <OptionSelect
                    id="automation-project"
                    label="Project"
                    options={projectOptions}
                    value={projectId}
                    onChange={setProjectId}
                    placeholder="Select a project"
                  />
                )}
              </Field>
              <Field>
                <FieldLabel htmlFor="automation-workflow">Workflow</FieldLabel>
                {processes.isLoading ? (
                  <FieldDescription role="status">
                    Loading workflows…
                  </FieldDescription>
                ) : processes.isError ? (
                  <>
                    <ErrorNotice error={processes.error} />
                    <Button
                      type="button"
                      variant="outline"
                      onClick={() => void processes.refetch()}
                    >
                      Retry workflows
                    </Button>
                  </>
                ) : workflowOptions.length === 0 ? (
                  <FieldDescription>
                    No enabled, approved workflows are available.
                  </FieldDescription>
                ) : (
                  <OptionSelect
                    id="automation-workflow"
                    label="Workflow"
                    options={workflowOptions}
                    value={workflowId}
                    onChange={setWorkflowId}
                    placeholder="Select a workflow"
                  />
                )}
              </Field>
              <Field>
                <FieldLabel htmlFor="automation-task-title">
                  Task title
                </FieldLabel>
                <Input
                  id="automation-task-title"
                  aria-invalid={titleTooLong}
                  value={title}
                  onChange={(event) => setTitle(event.target.value)}
                />
                <FieldDescription>
                  {titleTooLong
                    ? "Task title exceeds 128 bytes."
                    : "Required; up to 128 bytes."}
                </FieldDescription>
              </Field>
              <Field>
                <FieldLabel htmlFor="automation-task-request">
                  Request
                </FieldLabel>
                <Textarea
                  id="automation-task-request"
                  aria-invalid={requestTooLong}
                  value={request}
                  onChange={(event) => setRequest(event.target.value)}
                />
                <FieldDescription>
                  {requestTooLong
                    ? "Request exceeds 8,192 bytes."
                    : "Required; up to 8,192 bytes."}
                </FieldDescription>
              </Field>
              <Field>
                <FieldLabel htmlFor="automation-task-criteria">
                  Completion criteria
                </FieldLabel>
                <Textarea
                  id="automation-task-criteria"
                  aria-invalid={criteriaTooLong}
                  value={criteria}
                  onChange={(event) => setCriteria(event.target.value)}
                />
                <FieldDescription>
                  {criteriaTooLong
                    ? "Use at most 32 criteria, each up to 4,096 bytes."
                    : "Required; enter one criterion per line, up to 32. Each can be up to 4,096 bytes."}
                </FieldDescription>
              </Field>
            </>
          )}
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
