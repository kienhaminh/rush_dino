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
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { cn } from "@/lib/utils";
import type {
  BuildRepo,
  BuildSession,
  CreateBuildRepoInput,
  CreateBuildSessionInput,
} from "./api";
import { repoNameFromPath, statusLabel, statusTone } from "./buildMeta";
import { NewProjectDialog } from "./NewProjectDialog";

type SidebarFilterMode = "project" | "latest";

function sessionProjectName(session: BuildSession, repos: BuildRepo[]): string {
  const repo = session.repoId
    ? repos.find((item) => item.id === session.repoId)
    : undefined;
  return (
    repo?.name ?? session.projectName ?? repoNameFromPath(session.repoPath)
  );
}

function sessionActivityRank(session: BuildSession): number {
  const tone = statusTone(session.status);
  if (session.activeRunId || tone === "running") return 0;
  if (tone === "waiting") return 1;
  return 2;
}

function compareLatestSessions(a: BuildSession, b: BuildSession): number {
  const rankDiff = sessionActivityRank(a) - sessionActivityRank(b);
  if (rankDiff !== 0) return rankDiff;
  const aTime = Date.parse(a.updatedAt);
  const bTime = Date.parse(b.updatedAt);
  if (Number.isFinite(aTime) && Number.isFinite(bTime) && aTime !== bTime) {
    return bTime - aTime;
  }
  return b.updatedAt.localeCompare(a.updatedAt);
}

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
  /** All build sessions, filtered locally according to the sidebar mode. */
  sessions: BuildSession[];
  selectedProjectId: string | "all";
  activeSessionId?: string;
  onSelectProject: (projectId: string | "all") => void;
  onSelectSession: (sessionId: string) => void;
  onCreateProject: (input: CreateBuildRepoInput) => Promise<unknown>;
  creatingProject: boolean;
  onCreateSession: (input: CreateBuildSessionInput) => Promise<unknown>;
  creatingSession: boolean;
  /** Off inside the mobile Sheet, whose title already names the list. */
  showHeading?: boolean;
}) {
  const [filterMode, setFilterMode] = useState<SidebarFilterMode>("project");
  const [projectFormOpen, setProjectFormOpen] = useState(false);
  const [sessionFormOpen, setSessionFormOpen] = useState(false);

  const projectFilteredSessions = useMemo(
    () =>
      selectedProjectId === "all"
        ? sessions
        : sessions.filter((item) => item.repoId === selectedProjectId),
    [sessions, selectedProjectId],
  );

  const groups = useMemo(() => {
    const byKey = new Map<string, { name: string; items: BuildSession[] }>();
    for (const session of projectFilteredSessions) {
      const key = session.repoId ?? session.repoPath;
      const group = byKey.get(key) ?? {
        name: sessionProjectName(session, repos),
        items: [],
      };
      group.items.push(session);
      byKey.set(key, group);
    }
    return [...byKey.entries()];
  }, [projectFilteredSessions, repos]);

  const latestSessions = useMemo(
    () => [...sessions].sort(compareLatestSessions),
    [sessions],
  );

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

      <div className="flex shrink-0 items-center gap-1.5 px-2 pb-2">
        <ToggleGroup
          aria-label="Session filter"
          variant="segmented"
          size="sm"
          spacing={1}
          className="min-w-0 flex-1"
          value={[filterMode]}
          onValueChange={(values) => {
            const next = values[0] as SidebarFilterMode | undefined;
            if (next === "project" || next === "latest") setFilterMode(next);
          }}
        >
          <ToggleGroupItem value="project" className="flex-1">
            Projects
          </ToggleGroupItem>
          <ToggleGroupItem value="latest" className="flex-1">
            Latest
          </ToggleGroupItem>
        </ToggleGroup>
        <Button
          type="button"
          size="icon-sm"
          variant="ghost"
          aria-label="New project"
          title="New project"
          aria-haspopup="dialog"
          onClick={() => setProjectFormOpen(true)}
        >
          <Plus />
        </Button>
      </div>

      {projectFormOpen ? (
        <NewProjectDialog
          creating={creatingProject}
          onClose={() => setProjectFormOpen(false)}
          onCreate={async (input) => {
            await onCreateProject(input);
            setProjectFormOpen(false);
          }}
        />
      ) : null}

      {filterMode === "project" ? (
        <>
          <section aria-label="Projects" className="flex shrink-0 flex-col">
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
              {repos.map((repo) => (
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
                      <span className="truncate font-mono text-xs text-subtle-foreground">
                        {repo.defaultBranch}
                      </span>
                    </span>
                    <span className="font-mono text-xs text-subtle-foreground">
                      {repo.sessionCount}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          </section>

          {showHeading ? (
            <h2 className="flex h-7 shrink-0 items-center px-4 text-sm text-subtle-foreground">
              Build Sessions
            </h2>
          ) : null}
          <ScrollArea className="min-h-0 flex-1">
            <div className="flex flex-col gap-3 px-2 pb-3">
              {projectFilteredSessions.length === 0 ? (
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
                      <span className="min-w-0 flex-1 truncate">
                        {group.name}
                      </span>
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
        </>
      ) : (
        <>
          {showHeading ? (
            <h2 className="flex h-7 shrink-0 items-center px-4 text-sm text-subtle-foreground">
              Latest Sessions
            </h2>
          ) : null}
          <ScrollArea className="min-h-0 flex-1">
            <div className="flex flex-col gap-1 px-2 pb-3">
              {latestSessions.length === 0 ? (
                <p className="px-2 py-2 text-sm text-muted-foreground">
                  No build sessions here yet. Start one with New build or type a
                  prompt in the composer.
                </p>
              ) : (
                <ul
                  aria-label="Latest sessions"
                  className="flex flex-col gap-px"
                >
                  {latestSessions.map((session) => (
                    <li key={session.id}>
                      <SessionRow
                        session={session}
                        projectName={sessionProjectName(session, repos)}
                        indented={false}
                        selected={session.id === activeSessionId}
                        onSelect={() => onSelectSession(session.id)}
                      />
                    </li>
                  ))}
                </ul>
              )}
            </div>
          </ScrollArea>
        </>
      )}
    </div>
  );
}

function SessionRow({
  session,
  projectName,
  indented = true,
  selected,
  onSelect,
}: {
  session: BuildSession;
  projectName?: string;
  indented?: boolean;
  selected: boolean;
  onSelect: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onSelect}
      aria-current={selected ? "page" : undefined}
      className={cn(
        rowClass,
        indented && "pl-8",
        "aria-[current=page]:bg-sidebar-accent",
      )}
    >
      <span className="flex min-w-0 flex-1 flex-col gap-0.5">
        <span className="truncate text-sm text-foreground">
          {session.title}
        </span>
        <span className="flex min-w-0 items-center gap-1.5 text-xs text-subtle-foreground">
          {projectName ? (
            <>
              <span className="max-w-24 truncate font-medium text-muted-foreground">
                {projectName}
              </span>
              <span aria-hidden="true">·</span>
            </>
          ) : null}
          <span className="shrink-0">{statusLabel(session.status)}</span>
          <span aria-hidden="true">·</span>
          <span className="shrink-0 font-mono">
            {session.taskCounts.done}/{session.taskCounts.total} tasks
          </span>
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
  onCreate: (input: CreateBuildSessionInput) => Promise<void>;
}) {
  // Opens on the selected project, or the first one.
  const initial =
    repos.find((repo) => repo.id === selectedProjectId) ?? repos[0];
  const [title, setTitle] = useState("");
  const [repoId, setRepoId] = useState(initial?.id ?? "");
  const repoItems = repos.map((repo) => ({
    value: repo.id,
    label: `${repo.name} (${repo.defaultBranch})`,
  }));
  const chosenRepoId = repos.some((repo) => repo.id === repoId)
    ? repoId
    : (repos[0]?.id ?? "");

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!chosenRepoId) return;
    try {
      await onCreate({
        title: title.trim() || "New build session",
        repoId: chosenRepoId,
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
        <p className="text-xs text-subtle-foreground">
          Add a project folder before starting a session.
        </p>
      )}
      <div className="flex items-center justify-end gap-1.5">
        <Button type="button" size="sm" variant="ghost" onClick={onCancel}>
          Cancel
        </Button>
        <Button
          type="submit"
          size="sm"
          variant="secondary"
          disabled={creating || !chosenRepoId}
        >
          Create session
        </Button>
      </div>
    </form>
  );
}
