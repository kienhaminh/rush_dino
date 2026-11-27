import { useMemo, useState, type FormEvent } from "react";
import { FolderGit2, GitBranch, Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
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
import { StatusDot } from "@/components/ui/status-dot";
import { cn } from "@/lib/utils";
import type {
  BuildDispatchMode,
  BuildExecutionMode,
  BuildRepo,
  BuildSession,
} from "./api";
import {
  dispatchLabel,
  repoNameFromPath,
  statusLabel,
  statusTone,
} from "./buildMeta";
import { FormField } from "./InspectorSection";
import { DispatchSwitch, ModeSwitch } from "./ModeSwitch";

export type NewProjectInput = {
  path: string;
  name?: string;
  description?: string;
  defaultDispatchMode: BuildDispatchMode;
};

export type NewSessionInput = {
  title: string;
  repoId?: string;
  repoPath?: string;
  mode: BuildExecutionMode;
  dispatchMode: BuildDispatchMode;
};

const rowClass =
  "flex w-full items-start gap-2 rounded-md px-2 py-1.5 text-left transition-colors duration-(--motion-press) outline-none hover:bg-muted focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring";

/** The left column: "New build", the projects that filter the list, and the sessions. */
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
  showHeading = true,
}: {
  repos: BuildRepo[];
  /** The sessions of the selected project, or all of them. */
  sessions: BuildSession[];
  selectedProjectId: string | "all";
  activeSessionId?: string;
  onSelectProject: (projectId: string | "all") => void;
  onSelectSession: (sessionId: string) => void;
  onCreateProject: (input: NewProjectInput) => Promise<unknown>;
  creatingProject: boolean;
  onCreateSession: (input: NewSessionInput) => Promise<unknown>;
  creatingSession: boolean;
  /** Off inside the mobile Sheet, whose title already names the list. */
  showHeading?: boolean;
}) {
  const [projectFormOpen, setProjectFormOpen] = useState(false);
  const [sessionFormOpen, setSessionFormOpen] = useState(false);

  const groups = useMemo(() => {
    const byKey = new Map<string, { name: string; items: BuildSession[] }>();
    for (const session of sessions) {
      const repo = session.repoId
        ? repos.find((item) => item.id === session.repoId)
        : undefined;
      const key = session.repoId ?? session.repoPath;
      const group = byKey.get(key) ?? {
        name:
          repo?.name ??
          session.projectName ??
          repoNameFromPath(session.repoPath),
        items: [],
      };
      group.items.push(session);
      byKey.set(key, group);
    }
    return [...byKey.entries()];
  }, [sessions, repos]);

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-col gap-0.5 p-2">
        <Button
          type="button"
          variant="ghost"
          size="row"
          aria-expanded={sessionFormOpen}
          aria-controls="build-new-session"
          onClick={() => setSessionFormOpen((open) => !open)}
        >
          <Plus />
          New build
        </Button>
      </div>

      {sessionFormOpen ? (
        <NewSessionForm
          repos={repos}
          selectedProjectId={selectedProjectId}
          creating={creatingSession}
          onCancel={() => setSessionFormOpen(false)}
          onCreate={async (input) => {
            await onCreateSession(input);
            setSessionFormOpen(false);
          }}
        />
      ) : null}

      <section aria-label="Projects" className="flex shrink-0 flex-col">
        <div className="flex h-7 items-center gap-2 pr-2 pl-4">
          <h2 className="flex-1 text-sm text-subtle-foreground">Projects</h2>
          <Button
            type="button"
            size="xs"
            variant="ghost"
            aria-expanded={projectFormOpen}
            aria-controls="build-new-project"
            onClick={() => setProjectFormOpen((open) => !open)}
          >
            <Plus />
            New project
          </Button>
        </div>
        {projectFormOpen ? (
          <NewProjectForm
            creating={creatingProject}
            onCancel={() => setProjectFormOpen(false)}
            onCreate={async (input) => {
              await onCreateProject(input);
              setProjectFormOpen(false);
            }}
          />
        ) : null}
        <ul className="flex max-h-48 flex-col gap-px overflow-y-auto px-2 pb-2">
          <li>
            <button
              type="button"
              aria-pressed={selectedProjectId === "all"}
              onClick={() => onSelectProject("all")}
              className={cn(
                rowClass,
                "items-center aria-pressed:bg-sidebar-accent",
              )}
            >
              <span className="min-w-0 flex-1 truncate text-sm text-foreground">
                All projects
              </span>
              <span className="font-mono text-xs text-subtle-foreground">
                {repos.length}
              </span>
            </button>
          </li>
          {repos.map((repo) => {
            const autoRead = repo.assignments.filter((a) => a.autoRead).length;
            return (
              <li key={repo.id}>
                <button
                  type="button"
                  aria-pressed={selectedProjectId === repo.id}
                  onClick={() => onSelectProject(repo.id)}
                  className={cn(rowClass, "aria-pressed:bg-sidebar-accent")}
                >
                  <FolderGit2
                    className="mt-0.5 size-4 shrink-0 text-icon"
                    strokeWidth={1.75}
                    aria-hidden="true"
                  />
                  <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <span className="truncate text-sm text-foreground">
                      {repo.name}
                    </span>
                    <span className="flex min-w-0 items-center gap-1.5 text-xs text-subtle-foreground">
                      <span className="truncate font-mono">
                        {repo.defaultBranch}
                      </span>
                      <span aria-hidden="true">·</span>
                      <span className="truncate">
                        {repo.defaultDispatchMode === "assigned_bots"
                          ? `Bots auto-read (${autoRead})`
                          : `Main (${repo.assignments.length} bots)`}
                      </span>
                    </span>
                  </span>
                  <span className="font-mono text-xs text-subtle-foreground">
                    {repo.sessionCount}
                  </span>
                </button>
              </li>
            );
          })}
        </ul>
      </section>

      {showHeading ? (
        <h2 className="flex h-7 shrink-0 items-center px-4 text-sm text-subtle-foreground">
          Build Sessions
        </h2>
      ) : null}
      <ScrollArea className="min-h-0 flex-1">
        <div className="flex flex-col gap-3 px-2 pb-3">
          {sessions.length === 0 ? (
            <p className="px-2 py-2 text-sm text-muted-foreground">
              No build sessions here yet. Start one with New build or type a
              prompt in the composer.
            </p>
          ) : (
            groups.map(([key, group]) => (
              <section
                key={key}
                aria-label={group.name}
                className="flex flex-col gap-px"
              >
                <h3 className="flex h-7 items-center gap-2 px-2 text-sm font-medium text-foreground">
                  <FolderGit2
                    className="size-4 text-icon"
                    strokeWidth={1.75}
                    aria-hidden="true"
                  />
                  <span className="min-w-0 flex-1 truncate">{group.name}</span>
                  <span className="font-mono text-xs font-normal text-subtle-foreground">
                    {group.items.length}
                  </span>
                </h3>
                <ul className="flex flex-col gap-px">
                  {group.items.map((session) => (
                    <li key={session.id}>
                      <SessionRow
                        session={session}
                        selected={session.id === activeSessionId}
                        onSelect={() => onSelectSession(session.id)}
                      />
                    </li>
                  ))}
                </ul>
              </section>
            ))
          )}
        </div>
      </ScrollArea>
    </div>
  );
}

function SessionRow({
  session,
  selected,
  onSelect,
}: {
  session: BuildSession;
  selected: boolean;
  onSelect: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onSelect}
      aria-current={selected ? "page" : undefined}
      className={cn(rowClass, "pl-8 aria-[current=page]:bg-sidebar-accent")}
    >
      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="truncate text-sm text-foreground">
          {session.title}
        </span>
        <span className="flex min-w-0 items-center gap-1.5 text-xs text-subtle-foreground">
          <span className="shrink-0">{statusLabel(session.status)}</span>
          <span aria-hidden="true">·</span>
          <span className="shrink-0 font-mono">
            {session.taskCounts.done}/{session.taskCounts.total} tasks
          </span>
          {session.dispatchMode === "assigned_bots" ? (
            <>
              <span aria-hidden="true">·</span>
              <span className="shrink-0">Auto-read</span>
            </>
          ) : null}
          {session.branchName ? (
            <span className="inline-flex min-w-0 items-center gap-1 font-mono">
              <GitBranch className="size-3 shrink-0" aria-hidden="true" />
              <span className="truncate">{session.branchName}</span>
            </span>
          ) : null}
        </span>
      </span>
      {/* A live state pulses (design.md Motion); the wrapper carries it. */}
      <span
        className={cn(
          "mt-1.5 flex",
          statusTone(session.status) === "running" &&
            "animate-live motion-reduce:animate-none",
        )}
      >
        <StatusDot status={statusTone(session.status)} />
      </span>
    </button>
  );
}

function NewProjectForm({
  creating,
  onCancel,
  onCreate,
}: {
  creating: boolean;
  onCancel: () => void;
  onCreate: (input: NewProjectInput) => Promise<void>;
}) {
  const [path, setPath] = useState("");
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [dispatchMode, setDispatchMode] =
    useState<BuildDispatchMode>("main_coordinator");

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!path.trim()) return;
    try {
      await onCreate({
        path: path.trim(),
        name: name.trim() || undefined,
        description: description.trim() || undefined,
        defaultDispatchMode: dispatchMode,
      });
    } catch {
      // The page shows the error; the form stays open to retry.
    }
  };

  return (
    <form
      id="build-new-project"
      onSubmit={submit}
      className="mx-2 mb-2 flex flex-col gap-2 rounded-xl bg-item p-3"
    >
      <FormField id="new-project-path" label="Project folder path">
        <Input
          id="new-project-path"
          required
          placeholder="/path/to/repository"
          value={path}
          onChange={(event) => setPath(event.target.value)}
        />
      </FormField>
      <FormField id="new-project-name" label="Project name">
        <Input
          id="new-project-name"
          placeholder="Display name (optional)"
          value={name}
          onChange={(event) => setName(event.target.value)}
        />
      </FormField>
      <FormField id="new-project-desc" label="Description">
        <Input
          id="new-project-desc"
          placeholder="Short summary (optional)"
          value={description}
          onChange={(event) => setDescription(event.target.value)}
        />
      </FormField>
      <DispatchSwitch
        label="Default dispatch"
        mode={dispatchMode}
        onChange={setDispatchMode}
      />
      <div className="flex items-center justify-end gap-1.5">
        <Button type="button" size="sm" variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
        <Button
          type="submit"
          size="sm"
          variant="secondary"
          disabled={creating || !path.trim()}
        >
          Save project
        </Button>
      </div>
    </form>
  );
}

function NewSessionForm({
  repos,
  selectedProjectId,
  creating,
  onCancel,
  onCreate,
}: {
  repos: BuildRepo[];
  selectedProjectId: string | "all";
  creating: boolean;
  onCancel: () => void;
  onCreate: (input: NewSessionInput) => Promise<void>;
}) {
  // Opens on the selected project (or the first) with that project's defaults.
  const initial =
    repos.find((repo) => repo.id === selectedProjectId) ?? repos[0];
  const [title, setTitle] = useState("");
  const [repoId, setRepoId] = useState(initial?.id ?? "");
  const [repoPath, setRepoPath] = useState("");
  const [mode, setMode] = useState<BuildExecutionMode>(
    initial?.defaultExecutionMode ?? "auto_run",
  );
  const [dispatchMode, setDispatchMode] = useState<BuildDispatchMode>(
    initial?.defaultDispatchMode ?? "main_coordinator",
  );

  const repoItems = repos.map((repo) => ({
    value: repo.id,
    label: `${repo.name} (${repo.defaultBranch})`,
  }));
  const chosenRepoId = repoId || repos[0]?.id || "";

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    try {
      await onCreate({
        title: title.trim() || "New build session",
        repoId: chosenRepoId || undefined,
        repoPath: chosenRepoId ? undefined : repoPath.trim() || undefined,
        mode,
        dispatchMode,
      });
    } catch {
      // The page shows the error; the form stays open to retry.
    }
  };

  return (
    <form
      id="build-new-session"
      onSubmit={submit}
      className="mx-2 mb-2 flex flex-col gap-2 rounded-xl bg-item p-3"
    >
      <Input
        aria-label="Session title"
        placeholder="Feature or bugfix title…"
        value={title}
        onChange={(event) => setTitle(event.target.value)}
      />
      {repos.length > 0 ? (
        <Select
          items={repoItems}
          value={chosenRepoId}
          onValueChange={(value) => {
            if (typeof value !== "string") return;
            setRepoId(value);
            const found = repos.find((repo) => repo.id === value);
            if (found) {
              setMode(found.defaultExecutionMode);
              setDispatchMode(found.defaultDispatchMode);
            }
          }}
        >
          <SelectTrigger aria-label="Select project" className="w-full">
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="start" alignItemWithTrigger={false}>
            <SelectGroup>
              {repoItems.map((item) => (
                <SelectItem key={item.value} value={item.value}>
                  {item.label}
                </SelectItem>
              ))}
            </SelectGroup>
          </SelectContent>
        </Select>
      ) : (
        <Input
          aria-label="Repository path"
          placeholder="Repo path (optional, defaults to workspace)"
          value={repoPath}
          onChange={(event) => setRepoPath(event.target.value)}
        />
      )}
      <DispatchSwitch
        label="New session dispatch"
        mode={dispatchMode}
        onChange={setDispatchMode}
      />
      <ModeSwitch label="New session mode" mode={mode} onChange={setMode} />
      <p className="text-xs text-subtle-foreground">
        {dispatchLabel(dispatchMode)}
      </p>
      <div className="flex items-center justify-end gap-1.5">
        <Button type="button" size="sm" variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
        <Button type="submit" size="sm" variant="secondary" disabled={creating}>
          Create session
        </Button>
      </div>
    </form>
  );
}
