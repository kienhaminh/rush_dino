import { useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { NativeSelect } from "@/components/ui/native-select";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import type { Project } from "../projects/api";
import type { ProcessDefinition } from "../processes/api";
import { parseBudgetUsd } from "../../lib/budget";
import {
  newTaskCommandId,
  tasksApi,
  type TaskSummary,
  type WorkflowSelection,
} from "./api";

function parseLines(value: string) {
  return value
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
}

function byteLength(value: string) {
  return new TextEncoder().encode(value).length;
}

export function TaskEditor({
  detail,
  projects,
  processes,
  onClose,
  onSaved,
}: {
  detail?: TaskSummary;
  projects: Project[];
  processes: ProcessDefinition[];
  onClose: () => void;
  onSaved: () => Promise<void>;
}) {
  const [title, setTitle] = useState(detail?.title ?? "");
  const [requestText, setRequestText] = useState(detail?.request ?? "");
  const [criteria, setCriteria] = useState(detail?.criteria.join("\n") ?? "");
  const [projectId, setProjectId] = useState(
    detail?.projectId ?? projects.find((project) => project.path)?.id ?? "",
  );
  const [preferredProcessId, setPreferredProcessId] = useState(
    detail?.preferredProcessId ?? "",
  );
  const [workflowSelection, setWorkflowSelection] = useState<WorkflowSelection>(
    detail?.workflowSelection ?? "auto",
  );
  const [budget, setBudget] = useState(
    detail?.budgetUsd ? String(detail.budgetUsd) : "",
  );
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const identity = useRef({ payload: "", commandId: newTaskCommandId() });
  const availableProcesses = processes.filter(
    (process) =>
      process.enabled && (!process.mode || process.reviewState === "approved"),
  );
  const selectedUnavailableProcess = processes.find(
    (process) =>
      process.id === preferredProcessId &&
      !availableProcesses.some((candidate) => candidate.id === process.id),
  );

  const budgetUsd = parseBudgetUsd(budget);
  const budgetIsValid = budgetUsd !== undefined;

  async function save() {
    if (!budgetIsValid) return;
    const bodyWithoutIdentity = {
      expectedVersion: detail?.version ?? 0,
      title: title.trim(),
      request: requestText.trim(),
      criteria: parseLines(criteria),
      projectId,
      preferredProcessId:
        workflowSelection === "adaptive" ? null : preferredProcessId || null,
      workflowSelection,
      budgetUsd: budgetUsd ?? null,
    };
    if (workflowSelection === "pinned" && !preferredProcessId) return;
    const payload = JSON.stringify(bodyWithoutIdentity);
    if (identity.current.payload !== payload) {
      identity.current = { payload, commandId: newTaskCommandId() };
    }
    setBusy(true);
    setError("");
    try {
      const body = {
        ...bodyWithoutIdentity,
        commandId: identity.current.commandId,
      };
      if (detail) await tasksApi.update(detail.id, body);
      else await tasksApi.create(body);
      await onSaved();
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }

  const titleIsValid = byteLength(title.trim()) <= 128;
  const requestIsValid = byteLength(requestText.trim()) <= 8192;
  const criteriaItems = parseLines(criteria);
  const criteriaIsValid =
    criteriaItems.length >= 1 &&
    criteriaItems.length <= 32 &&
    criteriaItems.every((criterion) => byteLength(criterion) <= 4096);
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !busy) onClose();
      }}
    >
      <DialogContent
        showCloseButton={false}
        className="flex! h-[min(700px,90dvh)] min-h-0 flex-col overflow-hidden sm:max-w-xl"
      >
        <DialogHeader className="shrink-0">
          <DialogTitle>{detail ? "Edit task draft" : "New task"}</DialogTitle>
        </DialogHeader>
        <form
          className="flex min-h-0 flex-1 flex-col gap-3 overflow-hidden"
          onSubmit={(event) => {
            event.preventDefault();
            void save();
          }}
        >
          <ScrollArea
            className="min-h-0 flex-1"
            viewportProps={{ tabIndex: 0, "aria-label": "Task form" }}
          >
            <div className="space-y-4 p-1">
              <p className="text-sm text-muted-foreground">
                Describe the requested outcome and how you will judge it. The
                agent plans the steps when you start the task.
              </p>
              <label className="block space-y-1 text-sm font-medium">
                Title
                <Input
                  required
                  maxLength={128}
                  aria-label="Task title"
                  value={title}
                  onChange={(event) => setTitle(event.target.value)}
                  disabled={busy}
                />
                <span
                  className={`block text-xs font-normal ${titleIsValid ? "text-muted-foreground" : "text-destructive"}`}
                >
                  {!title.trim()
                    ? "Use a short descriptive title."
                    : titleIsValid
                      ? "Use a short descriptive title."
                      : "Title is too long; shorten it."}
                </span>
              </label>
              <label className="block space-y-1 text-sm font-medium">
                Project
                <NativeSelect
                  className="w-full"
                  aria-label="Task Project"
                  required
                  value={projectId}
                  onChange={(event) => setProjectId(event.target.value)}
                  disabled={busy}
                >
                  <option value="">Select Project</option>
                  {projects.map((project) => (
                    <option
                      key={project.id}
                      value={project.id}
                      disabled={!project.path}
                    >
                      {project.name}
                      {!project.path ? " · workspace required" : ""}
                    </option>
                  ))}
                </NativeSelect>
              </label>
              <label className="block space-y-1 text-sm font-medium">
                Request
                <Textarea
                  required
                  aria-label="Task request"
                  rows={5}
                  maxLength={8192}
                  value={requestText}
                  onChange={(event) => setRequestText(event.target.value)}
                  disabled={busy}
                />
                <span
                  className={`block text-xs font-normal ${requestIsValid ? "text-muted-foreground" : "text-destructive"}`}
                >
                  {requestIsValid
                    ? "Describe the requested outcome and context."
                    : "Request is too long; shorten it."}
                </span>
              </label>
              <label className="block space-y-1 text-sm font-medium">
                Acceptance criteria{" "}
                <span className="font-normal text-muted-foreground">
                  (one per line)
                </span>
                <Textarea
                  required
                  aria-label="Acceptance criteria"
                  rows={4}
                  value={criteria}
                  onChange={(event) => setCriteria(event.target.value)}
                  disabled={busy}
                />
                <span
                  className={`block text-xs font-normal ${criteriaIsValid ? "text-muted-foreground" : "text-destructive"}`}
                >
                  {criteriaItems.length > 32
                    ? "Add no more than 32 criteria."
                    : criteriaItems.some(
                          (criterion) => byteLength(criterion) > 4096,
                        )
                      ? "This criterion is too long; shorten it."
                      : criteriaItems.length === 0
                        ? "One observable condition per line, up to 32."
                        : "One observable condition per line, up to 32."}
                </span>
              </label>
              <label className="block space-y-1 text-sm font-medium">
                Workflow selection
                <NativeSelect
                  className="w-full"
                  aria-label="Workflow selection"
                  value={workflowSelection}
                  onChange={(event) => {
                    const next = event.target.value as WorkflowSelection;
                    setWorkflowSelection(next);
                    if (next === "adaptive") setPreferredProcessId("");
                  }}
                  disabled={busy}
                >
                  <option value="auto">Auto choose</option>
                  <option value="pinned">Pin a Workflow</option>
                  <option value="adaptive">Adaptive planning</option>
                </NativeSelect>
                <span className="block text-xs font-normal text-muted-foreground">
                  {workflowSelection === "auto"
                    ? "The planner chooses an enabled, approved Workflow. You can set a preference below."
                    : workflowSelection === "pinned"
                      ? "Use the selected Workflow for this Task phase."
                      : "Let the planner build adaptive script batches without selecting a fixed Workflow."}
                </span>
              </label>
              {workflowSelection !== "adaptive" ? (
                <label className="block space-y-1 text-sm font-medium">
                  {workflowSelection === "pinned"
                    ? "Pinned Workflow"
                    : "Preferred Workflow"}{" "}
                  {workflowSelection === "auto" ? (
                    <span className="font-normal text-muted-foreground">
                      (optional)
                    </span>
                  ) : null}
                  <NativeSelect
                    className="w-full"
                    aria-label="Preferred Workflow"
                    required={workflowSelection === "pinned"}
                    value={preferredProcessId}
                    onChange={(event) =>
                      setPreferredProcessId(event.target.value)
                    }
                    disabled={busy}
                  >
                    <option value="">
                      {workflowSelection === "pinned"
                        ? "Select a Workflow"
                        : "No preference"}
                    </option>
                    {selectedUnavailableProcess ? (
                      <option value={selectedUnavailableProcess.id} disabled>
                        {selectedUnavailableProcess.name} · unavailable
                      </option>
                    ) : null}
                    {availableProcesses.map((process) => (
                      <option key={process.id} value={process.id}>
                        {process.name}
                        {process.mode === "fixed"
                          ? " · fixed"
                          : process.mode === "adaptive"
                            ? " · adaptive"
                            : " · guided"}
                      </option>
                    ))}
                  </NativeSelect>
                  <span className="block text-xs font-normal text-muted-foreground">
                    Disabled and unapproved script Workflows cannot be selected
                    for a new Task.
                  </span>
                </label>
              ) : null}
              <label className="block space-y-1 text-sm font-medium">
                Budget (USD){" "}
                <span className="font-normal text-muted-foreground">
                  (optional)
                </span>
                <Input
                  aria-label="Task budget in USD"
                  inputMode="decimal"
                  placeholder="No budget"
                  aria-invalid={!budgetIsValid || undefined}
                  value={budget}
                  onChange={(event) => setBudget(event.target.value)}
                  disabled={busy}
                />
                <span
                  className={`block text-xs font-normal ${budgetIsValid ? "text-muted-foreground" : "text-destructive"}`}
                >
                  {budgetIsValid
                    ? "Stops priced model calls for this Task once it has spent this amount. Daily spend caps still apply."
                    : "Enter a positive USD amount, or leave it blank."}
                </span>
              </label>
              {error ? (
                <p role="alert" className="text-sm text-destructive">
                  {error}
                </p>
              ) : null}
            </div>
          </ScrollArea>
          <footer className="flex shrink-0 justify-end gap-2 border-t pt-3">
            <Button
              type="button"
              variant="outline"
              disabled={busy}
              onClick={onClose}
            >
              Cancel
            </Button>
            <Button
              type="submit"
              disabled={
                busy ||
                (workflowSelection === "pinned" && !preferredProcessId) ||
                !projectId ||
                !title.trim() ||
                !titleIsValid ||
                !requestText.trim() ||
                !requestIsValid ||
                !criteriaIsValid ||
                !budgetIsValid
              }
            >
              {busy ? "Saving…" : "Save draft"}
            </Button>
          </footer>
        </form>
      </DialogContent>
    </Dialog>
  );
}
