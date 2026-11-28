import { useState, type FormEvent, type ReactNode } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Play, XIcon } from "lucide-react";
import { ErrorNotice } from "@/components/AsyncContent";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  Sheet,
  SheetClose,
  SheetContent,
  SheetDescription,
  SheetTitle,
} from "@/components/ui/sheet";
import { StatusDot } from "@/components/ui/status-dot";
import { Textarea } from "@/components/ui/textarea";
import type { Agent } from "@/features/agents/api";
import {
  BOARD_COLUMNS,
  PRIORITY_OPTIONS,
  boardApi,
  boardKeys,
  type BotTask,
  type BotTaskPriority,
  type BotTaskStatus,
} from "./api";
import { AgentLabel, PriorityBars, TaskTime } from "./TaskLabels";
import {
  agentName,
  assigneeOptions,
  priorityLabel,
  statusLabel,
  statusTone,
} from "./taskMeta";

const statusOptions = BOARD_COLUMNS.map((col) => ({
  value: col.id,
  label: col.label,
}));

/**
 * The task drawer: a 440 px sheet at the right of the Board that shows a
 * card's fields and edits, dispatches or deletes it. `task` is the live row
 * from the Board's poll, so the read view follows bot changes.
 */
export function TaskDrawer({
  task,
  agents,
  onClose,
}: {
  task: BotTask;
  agents: readonly Agent[];
  onClose: () => void;
}) {
  const client = useQueryClient();
  const [editing, setEditing] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const agentMap = new Map(agents.map((agent) => [agent.id, agent]));

  const refresh = () => client.invalidateQueries({ queryKey: boardKeys.all });

  const dispatchMutation = useMutation({
    mutationFn: () =>
      boardApi.dispatch(task.id, {
        agentId: task.assignedAgent || undefined,
      }),
    onSuccess: refresh,
  });
  const deleteMutation = useMutation({
    mutationFn: () => boardApi.remove(task.id),
    onSuccess: async () => {
      await refresh();
      onClose();
    },
  });
  const busy = dispatchMutation.isPending || deleteMutation.isPending;

  return (
    <Sheet
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <SheetContent
        side="right"
        size="lg"
        showCloseButton={false}
        className="overflow-hidden"
      >
        <div className="flex min-h-0 flex-1 flex-col">
          <div className="flex h-12 flex-none items-center gap-2 border-b border-hair pr-3 pl-5">
            <span className="mr-auto flex min-w-0 items-center gap-1 text-sm text-subtle-foreground">
              Board <span aria-hidden="true">/</span>{" "}
              <code className="truncate font-mono text-xs text-muted-foreground">
                {task.id}
              </code>
            </span>
            <SheetClose
              render={
                <Button
                  variant="ghost"
                  size="icon-sm"
                  aria-label="Close task"
                  title="Close"
                />
              }
            >
              <XIcon />
            </SheetClose>
          </div>

          {editing ? (
            <TaskEditForm
              key={task.id}
              task={task}
              agents={agents}
              onDone={() => setEditing(false)}
            />
          ) : (
            <>
              <ScrollArea className="min-h-0 flex-1">
                <div className="flex flex-col gap-4 px-5 pt-4 pb-5">
                  <span
                    className={
                      statusTone[task.status] === "done"
                        ? "inline-flex h-6 items-center gap-2 self-start rounded-md bg-success-surface px-2 text-xs font-medium text-success"
                        : "inline-flex h-6 items-center gap-2 self-start rounded-md bg-muted px-2 text-xs font-medium text-muted-foreground"
                    }
                    data-tone={statusTone[task.status]}
                  >
                    <StatusDot status={statusTone[task.status]} />
                    {statusLabel(task.status)}
                  </span>
                  <SheetTitle size="lg">{task.title}</SheetTitle>
                  <SheetDescription className="sr-only">
                    Task details
                  </SheetDescription>

                  <dl className="grid grid-cols-[112px_minmax(0,1fr)] gap-y-1 text-sm">
                    <TaskField label="Assignee">
                      <AgentLabel
                        id={task.assignedAgent}
                        agents={agentMap}
                        size={20}
                      />
                    </TaskField>
                    <TaskField label="Created by">
                      <AgentLabel
                        id={task.createdBy}
                        agents={agentMap}
                        size={20}
                      />
                    </TaskField>
                    <TaskField label="Priority">
                      <PriorityBars priority={task.priority} />
                      {priorityLabel(task.priority)}
                    </TaskField>
                    <TaskField label="Expected proof">
                      <ExpectedProof value={task.expectedProof} />
                    </TaskField>
                    <TaskField label="Labels">
                      {task.labels.length > 0 ? (
                        <span className="flex flex-wrap gap-1">
                          {task.labels.map((label) => (
                            <Badge key={label} variant="outline">
                              {label}
                            </Badge>
                          ))}
                        </span>
                      ) : (
                        <span className="text-subtle-foreground">None</span>
                      )}
                    </TaskField>
                    <TaskField label="Created">
                      <TaskTime value={task.createdAt} />
                    </TaskField>
                    <TaskField label="Updated">
                      <TaskTime value={task.updatedAt} />
                    </TaskField>
                    {task.completedAt ? (
                      <TaskField label="Completed">
                        <TaskTime value={task.completedAt} />
                      </TaskField>
                    ) : null}
                  </dl>

                  <section aria-label="Description">
                    <h3 className="mb-1 text-sm font-medium text-subtle-foreground">
                      Description
                    </h3>
                    {task.description ? (
                      <p className="text-base leading-normal whitespace-pre-wrap break-words">
                        {task.description}
                      </p>
                    ) : (
                      <p className="text-base leading-normal text-subtle-foreground">
                        No description.
                      </p>
                    )}
                  </section>

                  <ErrorNotice
                    error={dispatchMutation.error ?? deleteMutation.error}
                  />
                </div>
              </ScrollArea>

              <div className="flex flex-none flex-wrap items-center gap-2 border-t border-hair px-4 py-3">
                {confirmDelete ? (
                  <>
                    <span className="mr-auto text-sm text-foreground">
                      Delete this task?
                    </span>
                    <Button
                      type="button"
                      size="sm"
                      variant="destructive"
                      disabled={busy}
                      onClick={() => deleteMutation.mutate()}
                    >
                      {deleteMutation.isPending
                        ? "Deleting…"
                        : "Confirm delete"}
                    </Button>
                    <Button
                      type="button"
                      size="sm"
                      variant="ghost"
                      disabled={busy}
                      onClick={() => setConfirmDelete(false)}
                    >
                      Cancel
                    </Button>
                  </>
                ) : (
                  <>
                    {task.assignedAgent ? (
                      <Button
                        type="button"
                        size="sm"
                        variant="secondary"
                        disabled={busy}
                        onClick={() => dispatchMutation.mutate()}
                      >
                        <Play data-icon="inline-start" />
                        {dispatchMutation.isPending
                          ? "Dispatching…"
                          : `Dispatch to ${agentName(task.assignedAgent, agentMap)}`}
                      </Button>
                    ) : null}
                    <Button
                      type="button"
                      size="sm"
                      variant="ghost"
                      disabled={busy}
                      onClick={() => setEditing(true)}
                    >
                      Edit
                    </Button>
                    <Button
                      type="button"
                      size="sm"
                      variant="ghost"
                      className="ml-auto"
                      disabled={busy}
                      onClick={() => setConfirmDelete(true)}
                    >
                      Delete
                    </Button>
                  </>
                )}
              </div>
            </>
          )}
        </div>
      </SheetContent>
    </Sheet>
  );
}

function TaskField({
  label,
  children,
}: {
  label: string;
  children: ReactNode;
}) {
  return (
    <div className="contents">
      <dt className="flex min-h-7 items-center text-subtle-foreground">
        {label}
      </dt>
      <dd className="flex min-h-7 min-w-0 items-center gap-2 text-foreground">
        {children}
      </dd>
    </div>
  );
}

function ExpectedProof({ value }: { value?: string | null }) {
  const text = value?.trim();
  if (!text) return <span className="text-subtle-foreground">None</span>;
  if (/^https?:\/\/\S+$/.test(text)) {
    return (
      <a
        className="break-words text-accent-foreground underline decoration-transparent underline-offset-4 hover:decoration-current"
        href={text}
        target="_blank"
        rel="noreferrer noopener"
      >
        {text}
      </a>
    );
  }
  return <span className="break-words">{text}</span>;
}

function TaskEditForm({
  task,
  agents,
  onDone,
}: {
  task: BotTask;
  agents: readonly Agent[];
  onDone: () => void;
}) {
  const client = useQueryClient();
  const [title, setTitle] = useState(task.title);
  const [description, setDescription] = useState(task.description);
  const [status, setStatus] = useState<BotTaskStatus>(task.status);
  const [priority, setPriority] = useState<BotTaskPriority>(task.priority);
  const [assignedAgent, setAssignedAgent] = useState(task.assignedAgent ?? "");
  const [expectedProof, setExpectedProof] = useState(task.expectedProof ?? "");
  const [labelsInput, setLabelsInput] = useState(task.labels.join(", "));
  const agentOptions = assigneeOptions(agents, task.assignedAgent ?? undefined);

  const saveMutation = useMutation({
    mutationFn: () =>
      boardApi.update(task.id, {
        title,
        description,
        status,
        priority,
        assignedAgent,
        expectedProof,
        labels: labelsInput
          .split(",")
          .map((item) => item.trim())
          .filter(Boolean),
      }),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: boardKeys.all });
      onDone();
    },
  });

  const handleSubmit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!title.trim() || saveMutation.isPending) return;
    saveMutation.mutate();
  };

  return (
    <form
      className="flex min-h-0 flex-1 flex-col"
      aria-label="Edit task"
      onSubmit={handleSubmit}
    >
      <ScrollArea className="min-h-0 flex-1">
        <div className="flex flex-col gap-4 px-5 pt-4 pb-5">
          <SheetTitle size="lg">Edit task</SheetTitle>
          <SheetDescription className="sr-only">
            Change the task's fields, then save.
          </SheetDescription>
          <FieldGroup>
            <Field>
              <FieldLabel htmlFor="board-task-title">Title</FieldLabel>
              <Input
                id="board-task-title"
                value={title}
                onChange={(event) => setTitle(event.target.value)}
                required
                autoFocus
              />
            </Field>
            <Field>
              <FieldLabel htmlFor="board-task-description">
                Description
              </FieldLabel>
              <Textarea
                id="board-task-description"
                rows={5}
                placeholder="Instructions, scope, or acceptance criteria for the bot…"
                value={description}
                onChange={(event) => setDescription(event.target.value)}
              />
            </Field>
            <div className="grid gap-3 sm:grid-cols-2">
              <Field>
                <FieldLabel>Status</FieldLabel>
                <FormSelect
                  label="Task status"
                  items={statusOptions}
                  value={status}
                  onChange={(value) => setStatus(value as BotTaskStatus)}
                />
              </Field>
              <Field>
                <FieldLabel>Priority</FieldLabel>
                <FormSelect
                  label="Task priority"
                  items={PRIORITY_OPTIONS}
                  value={priority}
                  onChange={(value) => setPriority(value as BotTaskPriority)}
                />
              </Field>
            </div>
            <Field>
              <FieldLabel>Assignee</FieldLabel>
              <FormSelect
                label="Assigned bot"
                items={agentOptions}
                value={assignedAgent}
                onChange={setAssignedAgent}
              />
            </Field>
            <Field>
              <FieldLabel htmlFor="board-task-proof">Expected proof</FieldLabel>
              <Input
                id="board-task-proof"
                placeholder="e.g. Link PR URL or test output"
                value={expectedProof}
                onChange={(event) => setExpectedProof(event.target.value)}
              />
            </Field>
            <Field>
              <FieldLabel htmlFor="board-task-labels">Labels</FieldLabel>
              <Input
                id="board-task-labels"
                placeholder="comma, separated, tags"
                value={labelsInput}
                onChange={(event) => setLabelsInput(event.target.value)}
              />
            </Field>
          </FieldGroup>
          <ErrorNotice error={saveMutation.error} />
        </div>
      </ScrollArea>
      <div className="flex flex-none flex-wrap items-center gap-2 border-t border-hair px-4 py-3">
        <Button
          type="button"
          size="sm"
          variant="ghost"
          className="ml-auto"
          disabled={saveMutation.isPending}
          onClick={onDone}
        >
          Cancel
        </Button>
        <Button
          type="submit"
          size="sm"
          disabled={saveMutation.isPending || !title.trim()}
        >
          {saveMutation.isPending ? "Saving…" : "Save task"}
        </Button>
      </div>
    </form>
  );
}

function FormSelect({
  label,
  items,
  value,
  onChange,
}: {
  label: string;
  items: { value: string; label: string }[];
  value: string;
  onChange: (value: string) => void;
}) {
  return (
    <Select
      items={items}
      value={value}
      onValueChange={(next) => onChange(next ?? "")}
    >
      <SelectTrigger aria-label={label} className="w-full">
        <SelectValue />
      </SelectTrigger>
      <SelectContent alignItemWithTrigger={false}>
        <SelectGroup>
          {items.map((option) => (
            <SelectItem key={option.value} value={option.value}>
              {option.label}
            </SelectItem>
          ))}
        </SelectGroup>
      </SelectContent>
    </Select>
  );
}
