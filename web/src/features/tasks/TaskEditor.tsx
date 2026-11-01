import { useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import type { Project } from "../projects/api";
import type { ProcessDefinition } from "../processes/api";
import {
  newTaskCommandId,
  tasksApi,
  type TaskSummary,
  type WorkflowSelection,
} from "./api";
import { TaskIdeaForm } from "./TaskIdeaForm";

function parseLines(value: string) {
  return value
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
}

function byteLength(value: string) {
  return new TextEncoder().encode(value).length;
}

type SelectOption = { value: string; label: string; disabled?: boolean };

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
  const [mode, setMode] = useState<"write" | "idea">("write");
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
  const projectOptions: SelectOption[] = [
    { value: "", label: "Select Project" },
    ...projects.map((project) => ({
      value: project.id,
      label: `${project.name}${!project.path ? " · workspace required" : ""}`,
      disabled: !project.path,
    })),
  ];
  const workflowSelectionOptions = [
    { value: "auto", label: "Auto choose" },
    { value: "pinned", label: "Pin a Workflow" },
    { value: "adaptive", label: "Adaptive planning" },
  ];
  const preferredProcessOptions: SelectOption[] = [
    {
      value: "",
      label:
        workflowSelection === "pinned" ? "Select a Workflow" : "No preference",
    },
    ...(selectedUnavailableProcess
      ? [
          {
            value: selectedUnavailableProcess.id,
            label: `${selectedUnavailableProcess.name} · unavailable`,
            disabled: true,
          },
        ]
      : []),
    ...availableProcesses.map((process) => ({
      value: process.id,
      label: `${process.name}${process.mode === "fixed" ? " · fixed" : process.mode === "adaptive" ? " · adaptive" : " · guided"}`,
    })),
  ];
  const selectedProjectId = projectOptions.some(
    (option) => option.value === projectId,
  )
    ? projectId
    : "";
  const selectedPreferredProcessId = preferredProcessOptions.some(
    (option) => option.value === preferredProcessId,
  )
    ? preferredProcessId
    : "";

  async function save() {
    const bodyWithoutIdentity = {
      expectedVersion: detail?.version ?? 0,
      title: title.trim(),
      request: requestText.trim(),
      criteria: parseLines(criteria),
      projectId,
      preferredProcessId:
        workflowSelection === "adaptive" ? null : preferredProcessId || null,
      workflowSelection,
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
          {detail ? null : (
            <Tabs
              value={mode}
              onValueChange={(value) => {
                if (value === "write" || value === "idea") setMode(value);
              }}
            >
              <TabsList aria-label="How to start the task">
                <TabsTrigger value="write" disabled={busy}>
                  Write it myself
                </TabsTrigger>
                <TabsTrigger value="idea" disabled={busy}>
                  Start from an idea
                </TabsTrigger>
              </TabsList>
            </Tabs>
          )}
        </DialogHeader>
        {mode === "idea" ? (
          <TaskIdeaForm
            projects={projects}
            onClose={onClose}
            onCreated={onSaved}
          />
        ) : (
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
                  <Select
                    items={projectOptions}
                    value={selectedProjectId}
                    onValueChange={(value) => {
                      if (value !== null) setProjectId(value);
                    }}
                    disabled={busy}
                    required
                  >
                    <SelectTrigger
                      className="w-full max-w-full"
                      aria-label="Task Project"
                    >
                      <SelectValue placeholder="Select Project" />
                    </SelectTrigger>
                    <SelectContent align="start" alignItemWithTrigger={false}>
                      <SelectGroup>
                        {projectOptions.map((option) => (
                          <SelectItem
                            key={`project-option:${option.value}`}
                            value={option.value}
                            disabled={option.disabled}
                          >
                            {option.label}
                          </SelectItem>
                        ))}
                      </SelectGroup>
                    </SelectContent>
                  </Select>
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
                  <Select
                    items={workflowSelectionOptions}
                    value={workflowSelection}
                    onValueChange={(value) => {
                      if (
                        value === "auto" ||
                        value === "pinned" ||
                        value === "adaptive"
                      ) {
                        setWorkflowSelection(value);
                        if (value === "adaptive") setPreferredProcessId("");
                      }
                    }}
                    disabled={busy}
                  >
                    <SelectTrigger
                      className="w-full max-w-full"
                      aria-label="Workflow selection"
                    >
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent align="start" alignItemWithTrigger={false}>
                      <SelectGroup>
                        {workflowSelectionOptions.map((option) => (
                          <SelectItem key={option.value} value={option.value}>
                            {option.label}
                          </SelectItem>
                        ))}
                      </SelectGroup>
                    </SelectContent>
                  </Select>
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
                    <Select
                      items={preferredProcessOptions}
                      value={selectedPreferredProcessId}
                      onValueChange={(value) => {
                        if (value !== null) setPreferredProcessId(value);
                      }}
                      disabled={busy}
                      required={workflowSelection === "pinned"}
                    >
                      <SelectTrigger
                        className="w-full max-w-full"
                        aria-label="Preferred Workflow"
                      >
                        <SelectValue
                          placeholder={
                            workflowSelection === "pinned"
                              ? "Select a Workflow"
                              : "No preference"
                          }
                        />
                      </SelectTrigger>
                      <SelectContent align="start" alignItemWithTrigger={false}>
                        <SelectGroup>
                          {preferredProcessOptions.map((option) => (
                            <SelectItem
                              key={`workflow-option:${option.value}`}
                              value={option.value}
                              disabled={option.disabled}
                            >
                              {option.label}
                            </SelectItem>
                          ))}
                        </SelectGroup>
                      </SelectContent>
                    </Select>
                    <span className="block text-xs font-normal text-muted-foreground">
                      Disabled and unapproved script Workflows cannot be
                      selected for a new Task.
                    </span>
                  </label>
                ) : null}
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
                  !criteriaIsValid
                }
              >
                {busy ? "Saving…" : "Save draft"}
              </Button>
            </footer>
          </form>
        )}
      </DialogContent>
    </Dialog>
  );
}
