import { useRef, useState } from "react";
import { CircleCheck, Plus, Workflow, X } from "lucide-react";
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
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import type { Project } from "../projects/api";
import type { ProcessDefinition } from "../processes/api";
import {
  newTaskCommandId,
  tasksApi,
  type TaskDetail,
  type TaskSummary,
  type WorkflowSelection,
} from "./api";
import { TaskIdeaForm } from "./TaskIdeaForm";

const TITLE_BYTES = 128;
const REQUEST_BYTES = 8192;
const CRITERION_BYTES = 4096;
const MAX_CRITERIA = 32;

function byteLength(value: string) {
  return new TextEncoder().encode(value).length;
}

// The dialog asks only for the request; the title is its first sentence.
function titleFromRequest(request: string) {
  const line = request.trim().split("\n")[0]?.trim() ?? "";
  const sentence = line.split(/(?<=[.!?])\s/)[0] ?? line;
  let title = sentence.replace(/[.!?]+$/, "");
  if (byteLength(title) <= TITLE_BYTES) return title;
  while (byteLength(`${title}…`) > TITLE_BYTES) title = title.slice(0, -1);
  return `${title.trimEnd()}…`;
}

function stepCount(process: ProcessDefinition) {
  const steps = process.graph?.nodes.length ?? 0;
  return steps ? `${steps} ${steps === 1 ? "step" : "steps"}` : null;
}

type SelectOption = { value: string; label: string; disabled?: boolean };

export function TaskEditor({
  detail,
  initialWorkflowId,
  projects,
  processes,
  onClose,
  onSaved,
}: {
  detail?: TaskSummary;
  initialWorkflowId?: string;
  projects: Project[];
  processes: ProcessDefinition[];
  onClose: () => void;
  onSaved: (task: TaskDetail, started: boolean) => Promise<void>;
}) {
  const [requestText, setRequestText] = useState(detail?.request ?? "");
  const [criteria, setCriteria] = useState<string[]>(
    detail?.criteria.length ? detail.criteria : [""],
  );
  const [projectId, setProjectId] = useState(
    detail?.projectId ?? projects.find((project) => project.path)?.id ?? "",
  );
  const [preferredProcessId, setPreferredProcessId] = useState(
    detail?.preferredProcessId ?? initialWorkflowId ?? "",
  );
  const [workflowSelection, setWorkflowSelection] = useState<WorkflowSelection>(
    detail?.workflowSelection ?? (initialWorkflowId ? "pinned" : "auto"),
  );
  const [mode, setMode] = useState<"write" | "idea">("write");
  const [busy, setBusy] = useState<"draft" | "start" | null>(null);
  const [error, setError] = useState("");
  const [triedSubmit, setTriedSubmit] = useState(false);
  const identity = useRef({ payload: "", commandId: newTaskCommandId() });
  const criterionRefs = useRef<(HTMLInputElement | null)[]>([]);
  const availableProcesses = processes.filter(
    (process) =>
      process.enabled && process.mode && process.reviewState === "approved",
  );
  const projectOptions: SelectOption[] = projects.map((project) => ({
    value: project.id,
    label: `${project.name}${!project.path ? " · workspace required" : ""}`,
    disabled: !project.path,
  }));
  const workflowOptions: SelectOption[] = availableProcesses.map((process) => ({
    value: process.id,
    label: process.name,
  }));
  const selectedProjectId = projectOptions.some(
    (option) => option.value === projectId,
  )
    ? projectId
    : "";
  const selectedWorkflowId = workflowOptions.some(
    (option) => option.value === preferredProcessId,
  )
    ? preferredProcessId
    : "";
  const pinned = workflowSelection === "pinned";

  const request = requestText.trim();
  const criteriaItems = criteria.map((item) => item.trim()).filter(Boolean);
  const requestIsValid = byteLength(request) <= REQUEST_BYTES;
  const criterionTooLong = criteriaItems.some(
    (criterion) => byteLength(criterion) > CRITERION_BYTES,
  );
  const missingCriteria = criteriaItems.length === 0;
  const missingWorkflow = pinned && !selectedWorkflowId;
  const canSubmit =
    !busy &&
    Boolean(selectedProjectId) &&
    Boolean(request) &&
    requestIsValid &&
    !criterionTooLong &&
    !missingWorkflow;

  async function save(start: boolean) {
    setTriedSubmit(true);
    if (!canSubmit || missingCriteria) return;
    const title =
      detail && detail.request.trim() === request
        ? detail.title
        : titleFromRequest(request);
    const bodyWithoutIdentity = {
      expectedVersion: detail?.version ?? 0,
      title,
      request,
      criteria: criteriaItems,
      projectId,
      preferredProcessId: pinned ? selectedWorkflowId : null,
      workflowSelection,
    };
    const payload = JSON.stringify(bodyWithoutIdentity);
    if (identity.current.payload !== payload) {
      identity.current = { payload, commandId: newTaskCommandId() };
    }
    setBusy(start ? "start" : "draft");
    setError("");
    try {
      const body = {
        ...bodyWithoutIdentity,
        commandId: identity.current.commandId,
      };
      let task = detail
        ? await tasksApi.update(detail.id, body)
        : await tasksApi.create(body);
      if (start) {
        task = await tasksApi.command(task.id, {
          action: "start",
          commandId: newTaskCommandId(),
          expectedVersion: task.version,
        });
      }
      await onSaved(task, start);
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(null);
    }
  }

  function addCriterion() {
    if (criteria.length >= MAX_CRITERIA) return;
    setCriteria([...criteria, ""]);
    requestAnimationFrame(() =>
      criterionRefs.current[criteria.length]?.focus(),
    );
  }

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !busy) onClose();
      }}
    >
      <DialogContent className="flex! h-[min(720px,90dvh)] min-h-0 flex-col overflow-hidden sm:max-w-xl">
        <DialogHeader className="shrink-0">
          <DialogTitle>{detail ? "Edit task draft" : "New task"}</DialogTitle>
          <DialogDescription>
            The coordinator picks it up and plans the work.
          </DialogDescription>
          {detail ? null : (
            <Tabs
              value={mode}
              onValueChange={(value) => {
                if (value === "write" || value === "idea") setMode(value);
              }}
            >
              <TabsList aria-label="How to start the task">
                <TabsTrigger value="write" disabled={Boolean(busy)}>
                  Write it myself
                </TabsTrigger>
                <TabsTrigger value="idea" disabled={Boolean(busy)}>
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
            onCreated={(task) => onSaved(task, true)}
          />
        ) : (
          <form
            className="flex min-h-0 flex-1 flex-col gap-3 overflow-hidden"
            onSubmit={(event) => {
              event.preventDefault();
              void save(true);
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
                event.preventDefault();
                void save(true);
              }
            }}
          >
            <ScrollArea
              className="min-h-0 flex-1"
              viewportProps={{ tabIndex: 0, "aria-label": "Task form" }}
            >
              <div className="flex flex-col gap-4 p-1">
                <div className="flex flex-col gap-1.5">
                  <span className="text-xs font-semibold text-muted-foreground">
                    Project
                  </span>
                  <Select
                    items={projectOptions}
                    value={selectedProjectId}
                    onValueChange={(value) => {
                      if (value !== null) setProjectId(value);
                    }}
                    disabled={Boolean(busy)}
                    required
                  >
                    <SelectTrigger
                      size="sm"
                      className="w-fit max-w-full"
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
                </div>
                <label className="flex flex-col gap-1.5">
                  <span className="text-xs font-semibold text-muted-foreground">
                    Request
                  </span>
                  <Textarea
                    required
                    aria-label="Task request"
                    rows={3}
                    maxLength={REQUEST_BYTES}
                    placeholder="Describe the outcome you want…"
                    value={requestText}
                    onChange={(event) => setRequestText(event.target.value)}
                    disabled={Boolean(busy)}
                  />
                  {!requestIsValid ? (
                    <span className="text-xs text-destructive">
                      Request is too long; shorten it.
                    </span>
                  ) : null}
                </label>
                <fieldset className="flex flex-col gap-1.5">
                  <legend className="mb-1.5 text-xs font-semibold text-muted-foreground">
                    Done when{" "}
                    <span className="font-normal">
                      The coordinator checks the result against these
                    </span>
                  </legend>
                  <ul className="flex flex-col gap-1" aria-label="Done when">
                    {criteria.map((criterion, index) => (
                      <li key={index} className="flex items-center gap-2">
                        <CircleCheck
                          className="size-4 shrink-0 text-muted-foreground"
                          aria-hidden="true"
                        />
                        <Input
                          ref={(node) => {
                            criterionRefs.current[index] = node;
                          }}
                          aria-label={`Criterion ${index + 1}`}
                          placeholder="Describe when the task is done…"
                          value={criterion}
                          maxLength={CRITERION_BYTES}
                          aria-invalid={
                            (triedSubmit && missingCriteria) ||
                            byteLength(criterion.trim()) > CRITERION_BYTES ||
                            undefined
                          }
                          disabled={Boolean(busy)}
                          onChange={(event) =>
                            setCriteria(
                              criteria.map((item, at) =>
                                at === index ? event.target.value : item,
                              ),
                            )
                          }
                          onKeyDown={(event) => {
                            if (
                              event.key === "Enter" &&
                              !event.metaKey &&
                              !event.ctrlKey
                            ) {
                              event.preventDefault();
                              addCriterion();
                            }
                          }}
                        />
                        {criteria.length > 1 ? (
                          <Button
                            type="button"
                            variant="ghost"
                            size="icon-sm"
                            aria-label={`Remove criterion ${index + 1}`}
                            disabled={Boolean(busy)}
                            onClick={() =>
                              setCriteria(
                                criteria.filter((_, at) => at !== index),
                              )
                            }
                          >
                            <X />
                          </Button>
                        ) : null}
                      </li>
                    ))}
                  </ul>
                  {triedSubmit && missingCriteria ? (
                    <span role="alert" className="text-xs text-destructive">
                      Add at least one criterion so the coordinator knows when
                      the task is done.
                    </span>
                  ) : criterionTooLong ? (
                    <span className="text-xs text-destructive">
                      A criterion is too long; shorten it.
                    </span>
                  ) : null}
                  {criteria.length < MAX_CRITERIA ? (
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      className="self-start"
                      disabled={Boolean(busy)}
                      onClick={addCriterion}
                    >
                      <Plus data-icon="inline-start" />
                      Add criterion
                    </Button>
                  ) : null}
                </fieldset>
                <div className="flex flex-col gap-1.5">
                  <span className="text-xs font-semibold text-muted-foreground">
                    How it runs
                  </span>
                  <ToggleGroup
                    multiple={false}
                    value={[pinned ? "pinned" : "decides"]}
                    onValueChange={(value) => {
                      if (value[0] === "pinned") setWorkflowSelection("pinned");
                      // Keep a saved adaptive choice; both let the planner decide.
                      else if (value[0] === "decides" && pinned)
                        setWorkflowSelection("auto");
                    }}
                    size="sm"
                    variant="segmented"
                    spacing={0.5}
                    className="self-start"
                    aria-label="How it runs"
                    disabled={Boolean(busy)}
                  >
                    <ToggleGroupItem value="decides">
                      Coordinator decides
                    </ToggleGroupItem>
                    <ToggleGroupItem value="pinned">
                      Use a workflow
                    </ToggleGroupItem>
                  </ToggleGroup>
                  {pinned ? (
                    <>
                      <Select
                        items={workflowOptions}
                        value={selectedWorkflowId}
                        onValueChange={(value) => {
                          if (value !== null) setPreferredProcessId(value);
                        }}
                        disabled={Boolean(busy)}
                        required
                      >
                        <SelectTrigger
                          size="sm"
                          className="w-fit max-w-full"
                          aria-label="Workflow"
                        >
                          <Workflow aria-hidden="true" />
                          <SelectValue placeholder="Select a Workflow" />
                        </SelectTrigger>
                        <SelectContent
                          align="start"
                          alignItemWithTrigger={false}
                          className="w-80"
                        >
                          <SelectGroup>
                            {availableProcesses.map((process) => (
                              <SelectItem key={process.id} value={process.id}>
                                <span className="flex min-w-0 flex-col">
                                  <span className="truncate">
                                    {process.name}
                                  </span>
                                  <span className="truncate text-xs text-muted-foreground">
                                    {[stepCount(process), process.purpose]
                                      .filter(Boolean)
                                      .join(" · ")}
                                  </span>
                                </span>
                              </SelectItem>
                            ))}
                          </SelectGroup>
                        </SelectContent>
                      </Select>
                      <p className="text-xs text-muted-foreground">
                        {initialWorkflowId && !selectedWorkflowId
                          ? "The requested Workflow is no longer available. Select another Workflow."
                          : availableProcesses.length
                            ? "The coordinator uses the selected Workflow and asks you in Needs you if something changes the goal."
                            : "No enabled, approved Workflow is available yet."}
                      </p>
                    </>
                  ) : (
                    <p className="text-xs text-muted-foreground">
                      The coordinator chooses a Workflow and plans its steps for
                      this Task.
                    </p>
                  )}
                </div>
                {error ? (
                  <p role="alert" className="text-sm text-destructive">
                    {error}
                  </p>
                ) : null}
              </div>
            </ScrollArea>
            <footer className="flex shrink-0 items-center gap-2 border-t pt-3">
              <span className="mr-auto text-xs text-muted-foreground">
                <kbd>⌘</kbd> <kbd>↩</kbd> to {detail ? "start" : "create"}
              </span>
              <Button
                type="button"
                variant="outline"
                disabled={!canSubmit}
                onClick={() => void save(false)}
              >
                {busy === "draft"
                  ? "Saving…"
                  : detail
                    ? "Save draft"
                    : "Save as draft"}
              </Button>
              <Button type="submit" disabled={!canSubmit}>
                {busy === "start"
                  ? "Starting…"
                  : detail
                    ? "Start task"
                    : "Create task"}
              </Button>
            </footer>
          </form>
        )}
      </DialogContent>
    </Dialog>
  );
}
