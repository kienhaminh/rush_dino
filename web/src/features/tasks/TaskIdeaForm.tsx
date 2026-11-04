import { useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { FileText, Plus, X } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Textarea } from "@/components/ui/textarea";
import { libraryApi, libraryKeys } from "../projects/library-api";
import type { Project } from "../projects/api";
import {
  newTaskCommandId,
  tasksApi,
  type ContextRef,
  type TaskDetail,
} from "./api";

const MAX_CONTEXT = 8;

const NEXT_STEPS = [
  "Rex prepares the task. Asks what is unclear in Needs you, at most a few questions.",
  "You approve the proposal: request, Done when and the Workflow.",
  "The Workflow starts. Later questions also arrive in Needs you.",
];

export function TaskIdeaForm({
  projects,
  onClose,
  onCreated,
}: {
  projects: Project[];
  onClose: () => void;
  onCreated: (task: TaskDetail) => Promise<void>;
}) {
  const [projectId, setProjectId] = useState(
    projects.find((project) => project.path)?.id ?? "",
  );
  const [idea, setIdea] = useState("");
  const [context, setContext] = useState<ContextRef[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const identity = useRef({ payload: "", commandId: newTaskCommandId() });
  const documents = useQuery({
    queryKey: libraryKeys.documents(projectId),
    queryFn: ({ signal }) => libraryApi.documents(projectId, signal),
    enabled: Boolean(projectId),
  });
  const project = projects.find((item) => item.id === projectId);
  const projectOptions = projects.map((item) => ({
    value: item.id,
    label: `${item.name}${!item.path ? " · workspace required" : ""}`,
    disabled: !item.path,
  }));
  const ready = Boolean(projectId && idea.trim()) && !busy;

  async function start() {
    if (!ready) return;
    const body = { expectedVersion: 0, projectId, idea: idea.trim(), context };
    const payload = JSON.stringify(body);
    if (identity.current.payload !== payload) {
      identity.current = { payload, commandId: newTaskCommandId() };
    }
    setBusy(true);
    setError("");
    try {
      const task = await tasksApi.createIdea({
        ...body,
        commandId: identity.current.commandId,
      });
      await onCreated(task);
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }

  const has = (ref: ContextRef) =>
    context.some((item) => item.root === ref.root && item.path === ref.path);

  return (
    <form
      className="flex min-h-0 flex-1 flex-col gap-3 overflow-hidden"
      onSubmit={(event) => {
        event.preventDefault();
        void start();
      }}
      onKeyDown={(event) => {
        if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
          event.preventDefault();
          void start();
        }
      }}
    >
      <ScrollArea
        className="min-h-0 flex-1"
        viewportProps={{ tabIndex: 0, "aria-label": "Idea form" }}
      >
        <div className="space-y-4 p-1">
          <p className="text-sm text-muted-foreground">
            Describe the idea. Rex turns it into a task you approve before any
            work runs.
          </p>
          <div className="flex flex-wrap items-center gap-2">
            <Select
              items={projectOptions}
              value={projectId}
              onValueChange={(value) => {
                if (value !== null) {
                  setProjectId(value);
                  setContext([]);
                }
              }}
              disabled={busy}
            >
              <SelectTrigger className="w-auto" aria-label="Task Project">
                <SelectValue placeholder="Select Project" />
              </SelectTrigger>
              <SelectContent align="start" alignItemWithTrigger={false}>
                <SelectGroup>
                  {projectOptions.map((option) => (
                    <SelectItem
                      key={option.value}
                      value={option.value}
                      disabled={option.disabled}
                    >
                      {option.label}
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
            {project ? <Badge variant="outline">PM: Rex</Badge> : null}
          </div>
          <label className="block space-y-1 text-sm font-medium">
            Idea{" "}
            <span className="font-normal text-muted-foreground">
              rough is fine
            </span>
            <Textarea
              required
              autoFocus
              aria-label="Idea"
              rows={6}
              maxLength={8192}
              value={idea}
              onChange={(event) => setIdea(event.target.value)}
              disabled={busy}
            />
          </label>
          <section className="space-y-2 rounded-lg border bg-muted/20 p-3">
            <h3 className="text-sm font-medium">What happens next</h3>
            <ol className="space-y-1.5 text-sm text-muted-foreground">
              {NEXT_STEPS.map((step, index) => (
                <li key={step} className="flex gap-2">
                  <span className="flex size-5 shrink-0 items-center justify-center rounded-full border text-xs">
                    {index + 1}
                  </span>
                  <span>{step}</span>
                </li>
              ))}
            </ol>
          </section>
          <section className="space-y-2">
            <h3 className="text-sm font-medium">
              Context{" "}
              <span className="font-normal text-muted-foreground">
                optional
              </span>
            </h3>
            <div className="flex flex-wrap items-center gap-2">
              {context.map((ref) => (
                <Badge key={`${ref.root}:${ref.path}`} variant="outline">
                  <FileText className="size-3" aria-hidden="true" />
                  {ref.path}
                  <button
                    type="button"
                    aria-label={`Remove ${ref.path}`}
                    disabled={busy}
                    onClick={() =>
                      setContext(context.filter((item) => item !== ref))
                    }
                  >
                    <X className="size-3" aria-hidden="true" />
                  </button>
                </Badge>
              ))}
              <Popover>
                <PopoverTrigger
                  render={
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      disabled={
                        busy || !projectId || context.length >= MAX_CONTEXT
                      }
                    />
                  }
                >
                  <Plus data-icon="inline-start" /> Add from Library
                </PopoverTrigger>
                <PopoverContent align="start" className="w-80">
                  <ScrollArea className="max-h-64">
                    {documents.isPending ? (
                      <p className="p-2 text-sm text-muted-foreground">
                        Loading documents…
                      </p>
                    ) : documents.data?.items.length ? (
                      <ul>
                        {documents.data.items.map((document) => {
                          const ref = {
                            root: document.root,
                            path: document.path,
                          };
                          return (
                            <li key={`${document.root}:${document.path}`}>
                              <button
                                type="button"
                                className="w-full rounded-md px-2 py-1.5 text-left text-sm hover:bg-muted disabled:opacity-50"
                                disabled={
                                  has(ref) || context.length >= MAX_CONTEXT
                                }
                                onClick={() => setContext([...context, ref])}
                              >
                                <span className="block truncate">
                                  {document.path}
                                </span>
                                <span className="block text-xs text-muted-foreground">
                                  {document.rootName}
                                </span>
                              </button>
                            </li>
                          );
                        })}
                      </ul>
                    ) : (
                      <p className="p-2 text-sm text-muted-foreground">
                        {documents.isError
                          ? "The Library could not be loaded."
                          : "This Project's Library has no documents."}
                      </p>
                    )}
                  </ScrollArea>
                </PopoverContent>
              </Popover>
            </div>
          </section>
          {error ? (
            <p role="alert" className="text-sm text-destructive">
              {error}
            </p>
          ) : null}
        </div>
      </ScrollArea>
      <footer className="flex shrink-0 items-center justify-end gap-2 border-t pt-3">
        <span className="mr-auto text-xs text-muted-foreground">
          ⌘ ↩ to start
        </span>
        <Button
          type="button"
          variant="outline"
          disabled={busy}
          onClick={onClose}
        >
          Cancel
        </Button>
        <Button type="submit" disabled={!ready}>
          {busy ? "Starting…" : "Start preparing"}
        </Button>
      </footer>
    </form>
  );
}
