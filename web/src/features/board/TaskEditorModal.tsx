import { useState, type FormEvent } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { ErrorNotice } from "@/components/AsyncContent";
import { Modal } from "@/components/Modal";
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

const selectClassName =
  "h-8 w-full rounded-md border border-input bg-transparent px-2.5 text-sm outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50";

export function TaskEditorModal({
  task,
  agents,
  onClose,
}: {
  task: BotTask;
  agents: Agent[];
  onClose: () => void;
}) {
  const client = useQueryClient();
  const [title, setTitle] = useState(task.title);
  const [description, setDescription] = useState(task.description);
  const [status, setStatus] = useState<BotTaskStatus>(task.status);
  const [priority, setPriority] = useState<BotTaskPriority>(task.priority);
  const [assignedAgent, setAssignedAgent] = useState(task.assignedAgent ?? "");
  const [expectedProof, setExpectedProof] = useState(task.expectedProof ?? "");
  const [labelsInput, setLabelsInput] = useState(task.labels.join(", "));
  const [confirmDelete, setConfirmDelete] = useState(false);

  const peerAgents = agents.filter((agent) => agent.id !== "main");

  const saveMutation = useMutation({
    mutationFn: async () => {
      const labels = labelsInput
        .split(",")
        .map((item) => item.trim())
        .filter(Boolean);
      return boardApi.update(task.id, {
        title,
        description,
        status,
        priority,
        assignedAgent,
        expectedProof,
        labels,
      });
    },
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: boardKeys.all });
      onClose();
    },
  });

  const dispatchMutation = useMutation({
    mutationFn: () =>
      boardApi.dispatch(task.id, {
        agentId: assignedAgent || undefined,
      }),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: boardKeys.all });
      onClose();
    },
  });

  const deleteMutation = useMutation({
    mutationFn: () => boardApi.remove(task.id),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: boardKeys.all });
      onClose();
    },
  });

  const busy =
    saveMutation.isPending ||
    dispatchMutation.isPending ||
    deleteMutation.isPending;

  const handleSubmit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!title.trim() || busy) return;
    saveMutation.mutate();
  };

  return (
    <Modal title="Edit task" busy={busy} onClose={onClose}>
      <form className="flex flex-col gap-4" onSubmit={handleSubmit}>
        <FieldGroup>
          <Field>
            <FieldLabel htmlFor="board-task-title">Title</FieldLabel>
            <Input
              id="board-task-title"
              aria-label="Task title"
              placeholder="e.g. Audit open PRs for regressions"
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
              aria-label="Task description"
              rows={4}
              placeholder="Instructions, scope, or acceptance criteria for the bot…"
              value={description}
              onChange={(event) => setDescription(event.target.value)}
            />
          </Field>

          <div className="grid gap-3 sm:grid-cols-3">
            <Field>
              <FieldLabel htmlFor="board-task-status">Column</FieldLabel>
              <select
                id="board-task-status"
                aria-label="Task column"
                className={selectClassName}
                value={status}
                onChange={(event) =>
                  setStatus(event.target.value as BotTaskStatus)
                }
              >
                {BOARD_COLUMNS.map((col) => (
                  <option key={col.id} value={col.id}>
                    {col.label}
                  </option>
                ))}
              </select>
            </Field>

            <Field>
              <FieldLabel htmlFor="board-task-priority">Priority</FieldLabel>
              <select
                id="board-task-priority"
                aria-label="Task priority"
                className={selectClassName}
                value={priority}
                onChange={(event) =>
                  setPriority(event.target.value as BotTaskPriority)
                }
              >
                {PRIORITY_OPTIONS.map((opt) => (
                  <option key={opt.value} value={opt.value}>
                    {opt.label}
                  </option>
                ))}
              </select>
            </Field>

            <Field>
              <FieldLabel htmlFor="board-task-agent">Assigned bot</FieldLabel>
              <select
                id="board-task-agent"
                aria-label="Assigned bot"
                className={selectClassName}
                value={assignedAgent}
                onChange={(event) => setAssignedAgent(event.target.value)}
              >
                <option value="">Unassigned</option>
                <option value="main">Dino (main)</option>
                {peerAgents.map((agent) => (
                  <option key={agent.id} value={agent.id}>
                    {agent.name}
                  </option>
                ))}
              </select>
            </Field>
          </div>

          <div className="grid gap-3 sm:grid-cols-2">
            <Field>
              <FieldLabel htmlFor="board-task-proof">
                Expected proof
              </FieldLabel>
              <Input
                id="board-task-proof"
                aria-label="Expected proof"
                placeholder="e.g. Link PR URL or test output"
                value={expectedProof}
                onChange={(event) => setExpectedProof(event.target.value)}
              />
            </Field>
            <Field>
              <FieldLabel htmlFor="board-task-labels">Labels</FieldLabel>
              <Input
                id="board-task-labels"
                aria-label="Task labels"
                placeholder="comma, separated, tags"
                value={labelsInput}
                onChange={(event) => setLabelsInput(event.target.value)}
              />
            </Field>
          </div>
        </FieldGroup>

        <ErrorNotice
          error={
            saveMutation.error ??
            dispatchMutation.error ??
            deleteMutation.error
          }
        />

        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2">
            {!confirmDelete ? (
              <Button
                type="button"
                variant="ghost"
                disabled={busy}
                onClick={() => setConfirmDelete(true)}
              >
                Delete
              </Button>
            ) : (
              <>
                <Button
                  type="button"
                  variant="destructive"
                  disabled={busy}
                  onClick={() => deleteMutation.mutate()}
                >
                  Confirm delete
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  disabled={busy}
                  onClick={() => setConfirmDelete(false)}
                >
                  Cancel
                </Button>
              </>
            )}
          </div>

          <div className="flex flex-wrap items-center gap-2">
            {assignedAgent ? (
              <Button
                type="button"
                variant="outline"
                disabled={busy}
                onClick={() => dispatchMutation.mutate()}
              >
                {dispatchMutation.isPending ? "Dispatching…" : "Dispatch to bot"}
              </Button>
            ) : null}
            <Button type="button" variant="ghost" disabled={busy} onClick={onClose}>
              Close
            </Button>
            <Button type="submit" disabled={busy || !title.trim()}>
              {saveMutation.isPending ? "Saving…" : "Save task"}
            </Button>
          </div>
        </div>
      </form>
    </Modal>
  );
}
