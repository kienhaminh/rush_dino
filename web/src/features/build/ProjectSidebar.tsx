import { useState, type FormEvent } from "react";
import { FolderGit2, GitBranch, Layers, Plus } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import { cn } from "@/lib/utils";
import type {
  BuildDispatchMode,
  BuildExecutionMode,
  BuildRepo,
  BuildSession,
  BuildSessionStatus,
} from "./api";

function statusLabel(status: BuildSessionStatus): string {
  switch (status) {
    case "intake":
      return "Intake";
    case "analyzing":
      return "Analyzing";
    case "planning":
      return "Planning";
    case "building":
      return "Building";
    case "reviewing":
      return "Reviewing";
    case "waiting_user":
      return "Waiting on you";
    case "done":
      return "Done";
    case "blocked":
      return "Blocked";
  }
}

function statusBadgeVariant(
  status: BuildSessionStatus,
): "default" | "secondary" | "destructive" | "outline" {
  switch (status) {
    case "done":
      return "default";
    case "blocked":
    case "waiting_user":
      return "destructive";
    case "building":
    case "reviewing":
    case "planning":
    case "analyzing":
      return "secondary";
    case "intake":
      return "outline";
  }
}

function repoNameFromPath(path: string): string {
  const normalized = path.replace(/\/+$/, "");
  const parts = normalized.split("/");
  return parts[parts.length - 1] || path;
}

export function ProjectSidebar({
  repos,
  sessions,
  selectedProjectId,
  activeSessionId,
  onSelectProject,
  onSelectSession,
  onCreateProject,
  creatingProject,
  onCreateSession,
  creatingSession,
}: {
  repos: BuildRepo[];
  sessions: BuildSession[];
  selectedProjectId: string | "all";
  activeSessionId?: string;
  onSelectProject: (projectId: string | "all") => void;
  onSelectSession: (sessionId: string) => void;
  onCreateProject: (input: {
    path: string;
    name?: string;
    description?: string;
    defaultDispatchMode: BuildDispatchMode;
  }) => Promise<unknown>;
  creatingProject: boolean;
  onCreateSession: (input: {
    title: string;
    repoId?: string;
    repoPath?: string;
    mode: BuildExecutionMode;
    dispatchMode: BuildDispatchMode;
  }) => Promise<unknown>;
  creatingSession: boolean;
}) {
  const [showNewProjectForm, setShowNewProjectForm] = useState(false);
  const [projectPathInput, setProjectPathInput] = useState("");
  const [projectNameInput, setProjectNameInput] = useState("");
  const [projectDescInput, setProjectDescInput] = useState("");
  const [projectDispatchInput, setProjectDispatchInput] =
    useState<BuildDispatchMode>("main_coordinator");

  const [showNewSessionForm, setShowNewSessionForm] = useState(false);
  const [newTitle, setNewTitle] = useState("");
  const [newRepoId, setNewRepoId] = useState("");
  const [newRepoPath, setNewRepoPath] = useState("");
  const [draftMode, setDraftMode] = useState<BuildExecutionMode>("auto_run");
  const [draftDispatchMode, setDraftDispatchMode] =
    useState<BuildDispatchMode>("main_coordinator");

  const effectiveProjectForNewSession =
    newRepoId ||
    (selectedProjectId !== "all" ? selectedProjectId : repos[0]?.id ?? "");

  const handleProjectSubmit = async (event: FormEvent) => {
    event.preventDefault();
    if (!projectPathInput.trim()) return;
    await onCreateProject({
      path: projectPathInput.trim(),
      name: projectNameInput.trim() || undefined,
      description: projectDescInput.trim() || undefined,
      defaultDispatchMode: projectDispatchInput,
    });
    setProjectPathInput("");
    setProjectNameInput("");
    setProjectDescInput("");
    setShowNewProjectForm(false);
  };

  const handleOpenNewSession = () => {
    const nextOpen = !showNewSessionForm;
    if (nextOpen) {
      const targetProject =
        repos.find(
          (r) =>
            r.id ===
            (selectedProjectId !== "all" ? selectedProjectId : repos[0]?.id),
        ) ?? repos[0];
      if (targetProject) {
        setNewRepoId(targetProject.id);
        setDraftMode(targetProject.defaultExecutionMode);
        setDraftDispatchMode(targetProject.defaultDispatchMode);
      }
    }
    setShowNewSessionForm(nextOpen);
  };

  const handleSessionSubmit = async (event: FormEvent) => {
    event.preventDefault();
    const title = newTitle.trim() || "New build session";
    const repoId = effectiveProjectForNewSession || undefined;
    await onCreateSession({
      title,
      repoId,
      repoPath: repoId ? undefined : newRepoPath.trim() || undefined,
      mode: draftMode,
      dispatchMode: draftDispatchMode,
    });
    setNewTitle("");
    setNewRepoPath("");
    setShowNewSessionForm(false);
  };

  return (
    <aside
      className="flex min-h-0 flex-col border-b border-border bg-card lg:border-r lg:border-b-0"
      aria-label="Projects and Build Sessions"
    >
      {/* Projects switcher */}
      <div className="border-b border-border">
        <div className="flex items-center justify-between gap-2 px-4 py-2.5">
          <div className="flex items-center gap-2">
            <FolderGit2 className="size-4 text-muted-foreground" />
            <h2 className="text-sm font-semibold">Projects</h2>
          </div>
          <Button
            type="button"
            size="xs"
            variant={showNewProjectForm ? "secondary" : "outline"}
            onClick={() => setShowNewProjectForm((prev) => !prev)}
          >
            <Plus className="size-3" />
            New project
          </Button>
        </div>

        {showNewProjectForm ? (
          <form
            onSubmit={handleProjectSubmit}
            className="flex flex-col gap-2 border-t border-border bg-muted/40 p-3 text-xs"
          >
            <div className="flex flex-col gap-1">
              <label htmlFor="new-project-path" className="font-medium">
                Project folder path
              </label>
              <Input
                id="new-project-path"
                required
                placeholder="/path/to/repository"
                value={projectPathInput}
                onChange={(e) => setProjectPathInput(e.target.value)}
              />
            </div>
            <div className="flex flex-col gap-1">
              <label htmlFor="new-project-name" className="font-medium">
                Project name
              </label>
              <Input
                id="new-project-name"
                placeholder="Display name (optional)"
                value={projectNameInput}
                onChange={(e) => setProjectNameInput(e.target.value)}
              />
            </div>
            <div className="flex flex-col gap-1">
              <label htmlFor="new-project-desc" className="font-medium">
                Description
              </label>
              <Input
                id="new-project-desc"
                placeholder="Short summary (optional)"
                value={projectDescInput}
                onChange={(e) => setProjectDescInput(e.target.value)}
              />
            </div>
            <fieldset className="flex flex-col gap-1">
              <legend className="font-medium">Default dispatch</legend>
              <div className="flex flex-wrap gap-2">
                <label className="inline-flex cursor-pointer items-center gap-1.5">
                  <input
                    type="radio"
                    name="new-project-dispatch"
                    value="main_coordinator"
                    checked={projectDispatchInput === "main_coordinator"}
                    onChange={() => setProjectDispatchInput("main_coordinator")}
                  />
                  <span>Main delegates</span>
                </label>
                <label className="inline-flex cursor-pointer items-center gap-1.5">
                  <input
                    type="radio"
                    name="new-project-dispatch"
                    value="assigned_bots"
                    checked={projectDispatchInput === "assigned_bots"}
                    onChange={() => setProjectDispatchInput("assigned_bots")}
                  />
                  <span>Assigned bots auto-read</span>
                </label>
              </div>
            </fieldset>
            <div className="flex justify-end gap-2">
              <Button
                type="button"
                size="xs"
                variant="ghost"
                onClick={() => setShowNewProjectForm(false)}
              >
                Cancel
              </Button>
              <Button
                type="submit"
                size="xs"
                disabled={creatingProject || !projectPathInput.trim()}
              >
                Save project
              </Button>
            </div>
          </form>
        ) : null}

        <div className="flex max-h-44 flex-col gap-1 overflow-y-auto px-2 pb-2">
          <button
            type="button"
            onClick={() => onSelectProject("all")}
            className={cn(
              "flex items-center justify-between rounded-md px-2.5 py-1.5 text-left text-xs transition-colors",
              selectedProjectId === "all"
                ? "bg-accent font-medium text-foreground"
                : "text-muted-foreground hover:bg-muted/60 hover:text-foreground",
            )}
          >
            <span>All projects</span>
            <Badge variant="outline">{repos.length}</Badge>
          </button>
          {repos.map((repo) => {
            const active = selectedProjectId === repo.id;
            const autoBots = repo.assignments.filter((a) => a.autoRead).length;
            return (
              <button
                key={repo.id}
                type="button"
                onClick={() => onSelectProject(repo.id)}
                className={cn(
                  "flex flex-col gap-1 rounded-md border px-2.5 py-1.5 text-left text-xs transition-colors",
                  active
                    ? "border-primary/40 bg-accent text-foreground"
                    : "border-transparent text-muted-foreground hover:bg-muted/60 hover:text-foreground",
                )}
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="truncate font-medium text-foreground">
                    {repo.name}
                  </span>
                  <Badge variant="outline">{repo.sessionCount}</Badge>
                </div>
                <div className="flex items-center justify-between gap-2 text-[11px]">
                  <span className="truncate font-mono">
                    {repo.defaultBranch}
                  </span>
                  <span>
                    {repo.defaultDispatchMode === "assigned_bots"
                      ? `Bots auto-read (${autoBots})`
                      : `Main (${repo.assignments.length} bots)`}
                  </span>
                </div>
              </button>
            );
          })}
        </div>
      </div>

      {/* Sessions list */}
      <div className="flex items-center justify-between gap-2 border-b border-border px-4 py-2.5">
        <div className="flex items-center gap-2">
          <Layers className="size-4 text-muted-foreground" />
          <h2 className="text-sm font-semibold">Build Sessions</h2>
        </div>
        <Button
          type="button"
          size="sm"
          variant={showNewSessionForm ? "secondary" : "default"}
          onClick={handleOpenNewSession}
        >
          <Plus className="size-3.5" />
          New build
        </Button>
      </div>

      {showNewSessionForm ? (
        <form
          onSubmit={handleSessionSubmit}
          className="flex flex-col gap-2 border-b border-border bg-muted/40 p-3 text-xs"
        >
          <div className="flex flex-col gap-1">
            <label htmlFor="new-session-title" className="font-medium">
              Session title
            </label>
            <Input
              id="new-session-title"
              aria-label="Session title"
              placeholder="Feature or bugfix title..."
              value={newTitle}
              onChange={(event) => setNewTitle(event.target.value)}
            />
          </div>
          {repos.length > 0 ? (
            <div className="flex flex-col gap-1">
              <label htmlFor="new-session-project" className="font-medium">
                Project
              </label>
              <select
                id="new-session-project"
                aria-label="Select project"
                className="h-8 rounded-md border border-input bg-background px-2 text-xs outline-none focus-visible:border-ring"
                value={effectiveProjectForNewSession}
                onChange={(event) => {
                  const rid = event.target.value;
                  setNewRepoId(rid);
                  const found = repos.find((r) => r.id === rid);
                  if (found) {
                    setDraftMode(found.defaultExecutionMode);
                    setDraftDispatchMode(found.defaultDispatchMode);
                  }
                }}
              >
                {repos.map((repo) => (
                  <option key={repo.id} value={repo.id}>
                    {repo.name} ({repo.defaultBranch})
                  </option>
                ))}
              </select>
            </div>
          ) : (
            <div className="flex flex-col gap-1">
              <label htmlFor="new-session-repo-path" className="font-medium">
                Repository path
              </label>
              <Input
                id="new-session-repo-path"
                aria-label="Repository path"
                placeholder="Repo path (optional, defaults to workspace)"
                value={newRepoPath}
                onChange={(event) => setNewRepoPath(event.target.value)}
              />
            </div>
          )}

          <fieldset className="flex flex-col gap-1">
            <legend className="font-medium">Dispatch mode</legend>
            <div className="flex flex-wrap gap-2">
              <label className="inline-flex cursor-pointer items-center gap-1.5">
                <input
                  type="radio"
                  name="new-session-dispatch"
                  value="main_coordinator"
                  checked={draftDispatchMode === "main_coordinator"}
                  onChange={() => setDraftDispatchMode("main_coordinator")}
                />
                <span>Main delegates</span>
              </label>
              <label className="inline-flex cursor-pointer items-center gap-1.5">
                <input
                  type="radio"
                  name="new-session-dispatch"
                  value="assigned_bots"
                  checked={draftDispatchMode === "assigned_bots"}
                  onChange={() => setDraftDispatchMode("assigned_bots")}
                />
                <span>Assigned bots auto-read</span>
              </label>
            </div>
          </fieldset>

          <fieldset className="flex flex-col gap-1">
            <legend className="font-medium">Execution mode</legend>
            <div className="flex flex-wrap gap-2">
              <label className="inline-flex cursor-pointer items-center gap-1.5">
                <input
                  type="radio"
                  name="new-session-mode"
                  value="auto_run"
                  checked={draftMode === "auto_run"}
                  onChange={() => setDraftMode("auto_run")}
                />
                <span>Auto-run</span>
              </label>
              <label className="inline-flex cursor-pointer items-center gap-1.5">
                <input
                  type="radio"
                  name="new-session-mode"
                  value="confirm_plan"
                  checked={draftMode === "confirm_plan"}
                  onChange={() => setDraftMode("confirm_plan")}
                />
                <span>Review plan first</span>
              </label>
            </div>
          </fieldset>

          <div className="flex items-center justify-end gap-2">
            <Button
              type="button"
              size="xs"
              variant="ghost"
              onClick={() => setShowNewSessionForm(false)}
            >
              Cancel
            </Button>
            <Button type="submit" size="xs" disabled={creatingSession}>
              Create session
            </Button>
          </div>
        </form>
      ) : null}

      <ScrollArea className="min-h-0 flex-1">
        <div className="flex flex-col gap-1.5 p-2">
          {sessions.length === 0 ? (
            <p className="px-2 py-4 text-xs text-muted-foreground">
              No build sessions in this view yet. Start one with New build or
              type a prompt in the thread.
            </p>
          ) : (
            sessions.map((session) => {
              const selected = session.id === activeSessionId;
              return (
                <button
                  key={session.id}
                  type="button"
                  onClick={() => onSelectSession(session.id)}
                  className={cn(
                    "flex w-full flex-col gap-1.5 rounded-lg border p-2.5 text-left transition-colors",
                    selected
                      ? "border-primary/40 bg-accent"
                      : "border-transparent hover:bg-muted/60",
                  )}
                >
                  <div className="flex items-start justify-between gap-2">
                    <span className="line-clamp-2 text-xs font-medium text-foreground">
                      {session.title}
                    </span>
                    <Badge variant={statusBadgeVariant(session.status)}>
                      {statusLabel(session.status)}
                    </Badge>
                  </div>
                  <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
                    <span className="truncate font-mono">
                      {session.projectName ?? repoNameFromPath(session.repoPath)}
                    </span>
                    <Badge variant="outline">
                      {session.dispatchMode === "assigned_bots"
                        ? "Auto-read"
                        : "Main"}
                    </Badge>
                    {session.branchName ? (
                      <span className="inline-flex items-center gap-1 font-mono">
                        <GitBranch className="size-3" />
                        {session.branchName}
                      </span>
                    ) : null}
                    <span className="ml-auto">
                      {session.taskCounts.done}/{session.taskCounts.total} tasks
                    </span>
                  </div>
                </button>
              );
            })
          )}
        </div>
      </ScrollArea>
    </aside>
  );
}
