import { useMemo, useRef, useState, type ReactNode } from "react";
import {
  Check,
  Folder,
  FolderOpen,
  ListFilter,
  MessageCircle,
  Pin,
  PinOff,
  Plus,
  Search,
  X,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { StatusDot } from "@/components/ui/status-dot";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { cn } from "@/lib/utils";
import type { BuildRepo, BuildSession, CreateBuildRepoInput } from "./api";
import { statusLabel, statusTone } from "./buildMeta";
import { NewProjectDialog } from "./NewProjectDialog";

/** Sessions whose project was removed sit under this pseudo project. */
const NO_PROJECT = "no-project";

const rowClass =
  "flex h-7.5 w-full min-w-0 items-center gap-2.5 rounded-lg px-2 text-left text-sm text-foreground transition-colors duration-(--motion-press) outline-none hover:bg-muted hover:duration-0 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring";
const iconClass = "size-4 shrink-0 text-muted-foreground";

type SidebarMode = "projects" | "latest";

/** Newest first by last update. */
function compareLatestSessions(a: BuildSession, b: BuildSession): number {
  const aTime = Date.parse(a.updatedAt);
  const bTime = Date.parse(b.updatedAt);
  if (Number.isFinite(aTime) && Number.isFinite(bTime) && aTime !== bTime) {
    return bTime - aTime;
  }
  return b.updatedAt.localeCompare(a.updatedAt);
}

export type PinTarget = { kind: "project" | "session"; id: string };

/** The left column: session counts with New thread, Search and View, then Pinned and the Projects tree or the Latest list. */
export function ProjectSidebar({
  repos,
  sessions,
  openProjectId,
  activeSessionId,
  onSelectProject,
  onSelectSession,
  onNewThread,
  onPin,
  onCreateProject,
  creatingProject,
}: {
  repos: BuildRepo[];
  /** Every session; the tree shows those of the open project. */
  sessions: BuildSession[];
  /** The project of the thread shown, expanded in the tree. */
  openProjectId?: string;
  activeSessionId?: string;
  onSelectProject: (projectId: string) => void;
  onSelectSession: (sessionId: string) => void;
  onNewThread: () => void;
  onPin: (target: PinTarget, pinned: boolean) => void;
  onCreateProject: (input: CreateBuildRepoInput) => Promise<unknown>;
  creatingProject: boolean;
}) {
  const [mode, setMode] = useState<SidebarMode>("projects");
  const [projectFormOpen, setProjectFormOpen] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);
  const [query, setQuery] = useState("");
  // The open project starts expanded; the operator may fold it.
  const [folded, setFolded] = useState<string | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);

  const projects = useMemo(() => {
    const known = new Set(repos.map((repo) => repo.id));
    const byProject = new Map<string, BuildSession[]>();
    for (const session of sessions) {
      const key =
        session.repoId && known.has(session.repoId)
          ? session.repoId
          : NO_PROJECT;
      byProject.set(key, [...(byProject.get(key) ?? []), session]);
    }
    const items = repos.map((repo) => ({
      id: repo.id,
      name: repo.name,
      repo: repo as BuildRepo | undefined,
      sessions: byProject.get(repo.id) ?? [],
    }));
    const orphans = byProject.get(NO_PROJECT);
    if (orphans) {
      items.push({
        id: NO_PROJECT,
        name: "No project",
        repo: undefined,
        sessions: orphans,
      });
    }
    return items;
  }, [repos, sessions]);

  const pinned = useMemo(() => {
    const items: { at: string; node: PinnedItem }[] = [];
    for (const repo of repos) {
      if (repo.pinnedAt) items.push({ at: repo.pinnedAt, node: { repo } });
    }
    for (const session of sessions) {
      if (session.pinnedAt)
        items.push({ at: session.pinnedAt, node: { session } });
    }
    return items.sort((a, b) => a.at.localeCompare(b.at)).map((i) => i.node);
  }, [repos, sessions]);

  // The shown session's folder is open, even when its project was removed.
  const openKey =
    projects.find((project) =>
      project.sessions.some((session) => session.id === activeSessionId),
    )?.id ?? openProjectId;

  const needle = query.trim().toLowerCase();
  const tree = needle
    ? projects
        .map((project) =>
          project.name.toLowerCase().includes(needle)
            ? project
            : {
                ...project,
                sessions: project.sessions.filter((session) =>
                  session.title.toLowerCase().includes(needle),
                ),
              },
        )
        .filter(
          (project) =>
            project.sessions.length > 0 ||
            project.name.toLowerCase().includes(needle),
        )
    : projects;

  const latest = useMemo(() => {
    const items = projects.flatMap((project) =>
      project.sessions.map((session) => ({
        session,
        projectName: project.name,
      })),
    );
    return items.sort((a, b) => compareLatestSessions(a.session, b.session));
  }, [projects]);
  const latestShown = needle
    ? latest.filter(
        (item) =>
          item.session.title.toLowerCase().includes(needle) ||
          item.projectName.toLowerCase().includes(needle),
      )
    : latest;

  // Sessions that wait on the operator, and those the team is working on.
  const needYou = sessions.filter(
    (session) => statusTone(session.status) === "waiting",
  ).length;
  const running = sessions.filter(
    (session) => statusTone(session.status) === "running",
  ).length;

  const closeSearch = () => {
    setSearchOpen(false);
    setQuery("");
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 flex-col gap-1 p-2 pb-0">
        <div className="flex h-8 items-center gap-1 pl-2">
          <p
            aria-label="Session counts"
            className="flex min-w-0 flex-1 items-center gap-3 truncate text-sm text-muted-foreground"
          >
            <span>
              <span className="text-foreground tabular-nums">{needYou}</span>{" "}
              Need You
            </span>
            <span>
              <span className="text-foreground tabular-nums">{running}</span>{" "}
              Running
            </span>
          </p>
          <Button
            type="button"
            size="icon-sm"
            variant="ghost"
            aria-label="New thread"
            title="New thread"
            onClick={onNewThread}
          >
            <Plus />
          </Button>
          <Button
            type="button"
            size="icon-sm"
            variant="ghost"
            aria-label="Search"
            title="Search"
            aria-expanded={searchOpen}
            onClick={() => {
              if (searchOpen) {
                closeSearch();
                return;
              }
              setSearchOpen(true);
              requestAnimationFrame(() => searchRef.current?.focus());
            }}
          >
            <Search />
          </Button>
          <DropdownMenu>
            <DropdownMenuTrigger
              render={
                <Button
                  type="button"
                  size="icon-sm"
                  variant="ghost"
                  aria-label="View"
                  title="View"
                />
              }
            >
              <ListFilter />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className="min-w-40">
              {(
                [
                  ["projects", "Projects"],
                  ["latest", "Latest"],
                ] as const
              ).map(([value, label]) => (
                <DropdownMenuItem
                  key={value}
                  aria-current={mode === value ? "true" : undefined}
                  onClick={() => setMode(value)}
                >
                  <span className="min-w-0 flex-1">{label}</span>
                  {mode === value ? <Check aria-hidden="true" /> : null}
                </DropdownMenuItem>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
        {searchOpen ? (
          <div className="flex h-7.5 items-center gap-2.5 rounded-lg bg-muted px-2">
            <Search
              className={iconClass}
              strokeWidth={1.75}
              aria-hidden="true"
            />
            <input
              ref={searchRef}
              type="search"
              aria-label="Search projects and threads"
              placeholder="Search"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Escape") closeSearch();
              }}
              className="min-w-0 flex-1 bg-transparent text-sm text-foreground outline-none placeholder:text-subtle-foreground [&::-webkit-search-cancel-button]:hidden"
            />
            <button
              type="button"
              aria-label="Close search"
              onClick={closeSearch}
              className="grid size-5 place-items-center rounded-sm text-icon hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring"
            >
              <X className="size-3.5" aria-hidden="true" />
            </button>
          </div>
        ) : null}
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

      <ScrollArea className="min-h-0 flex-1">
        <div className="flex flex-col px-2 pb-3">
          {pinned.length > 0 && !needle ? (
            <section aria-label="Pinned" className="flex flex-col">
              <SectionLabel>Pinned</SectionLabel>
              <ul className="flex flex-col">
                {pinned.map((item) =>
                  item.repo ? (
                    <li key={`repo-${item.repo.id}`} className="group relative">
                      <button
                        type="button"
                        className={cn(rowClass, "pr-8")}
                        onClick={() => {
                          if (item.repo!.id !== openKey) {
                            onSelectProject(item.repo!.id);
                          }
                        }}
                      >
                        <Folder
                          className={iconClass}
                          strokeWidth={1.75}
                          aria-hidden="true"
                        />
                        <span className="min-w-0 flex-1 truncate">
                          {item.repo.name}
                        </span>
                      </button>
                      <PinButton
                        pinned
                        name={item.repo.name}
                        onClick={() =>
                          onPin({ kind: "project", id: item.repo!.id }, false)
                        }
                      />
                    </li>
                  ) : (
                    <li
                      key={`session-${item.session.id}`}
                      className="group relative"
                    >
                      <SessionRow
                        session={item.session}
                        selected={item.session.id === activeSessionId}
                        icon
                        onSelect={() => onSelectSession(item.session.id)}
                      />
                      <PinButton
                        pinned
                        name={item.session.title}
                        onClick={() =>
                          onPin({ kind: "session", id: item.session.id }, false)
                        }
                      />
                    </li>
                  ),
                )}
              </ul>
            </section>
          ) : null}

          {mode === "latest" ? (
            <section aria-label="Latest" className="flex flex-col">
              <SectionLabel>Latest Sessions</SectionLabel>
              {latestShown.length === 0 ? (
                <p className="px-2 py-1.5 text-sm text-muted-foreground">
                  {needle
                    ? "No project or thread matches."
                    : "No threads yet. Start one with the + button."}
                </p>
              ) : (
                <ul aria-label="Latest sessions" className="flex flex-col">
                  {latestShown.map(({ session, projectName }) => (
                    <li key={session.id} className="group relative">
                      <SessionRow
                        session={session}
                        selected={session.id === activeSessionId}
                        icon
                        projectName={projectName}
                        onSelect={() => onSelectSession(session.id)}
                      />
                      <PinButton
                        pinned={Boolean(session.pinnedAt)}
                        name={session.title}
                        onClick={() =>
                          onPin(
                            { kind: "session", id: session.id },
                            !session.pinnedAt,
                          )
                        }
                      />
                    </li>
                  ))}
                </ul>
              )}
            </section>
          ) : (
            <section aria-label="Projects" className="flex flex-col">
              <div className="mt-3.5 flex h-7 items-center gap-2 pr-1 pl-2">
                <h2 className="min-w-0 flex-1 truncate text-sm text-subtle-foreground">
                  Projects
                </h2>
                <Button
                  type="button"
                  size="icon-xs"
                  variant="ghost"
                  aria-label="New project"
                  title="New project"
                  aria-haspopup="dialog"
                  onClick={() => setProjectFormOpen(true)}
                >
                  <Plus />
                </Button>
              </div>
              {tree.length === 0 ? (
                <p className="px-2 py-1.5 text-sm text-muted-foreground">
                  {needle
                    ? "No project or thread matches."
                    : "Add a project folder with New project."}
                </p>
              ) : (
                <ul className="flex flex-col">
                  {tree.map((project) => {
                    const expanded = needle
                      ? true
                      : project.id === openKey && folded !== project.id;
                    const FolderIcon = expanded ? FolderOpen : Folder;
                    return (
                      <li key={project.id} className="flex flex-col">
                        <div className="group relative">
                          <button
                            type="button"
                            aria-expanded={expanded}
                            className={cn(rowClass, project.repo && "pr-8")}
                            onClick={() => {
                              if (project.id === openKey) {
                                setFolded(expanded ? project.id : null);
                                return;
                              }
                              setFolded(null);
                              if (project.repo) {
                                onSelectProject(project.id);
                              } else if (project.sessions[0]) {
                                onSelectSession(project.sessions[0].id);
                              }
                            }}
                          >
                            <FolderIcon
                              className={iconClass}
                              strokeWidth={1.75}
                              aria-hidden="true"
                            />
                            <span className="min-w-0 flex-1 truncate">
                              {project.name}
                            </span>
                          </button>
                          {project.repo ? (
                            <PinButton
                              pinned={Boolean(project.repo.pinnedAt)}
                              name={project.name}
                              onClick={() =>
                                onPin(
                                  { kind: "project", id: project.id },
                                  !project.repo?.pinnedAt,
                                )
                              }
                            />
                          ) : null}
                        </div>
                        {expanded && project.sessions.length > 0 ? (
                          <ul
                            aria-label={`${project.name} threads`}
                            className="flex flex-col"
                          >
                            {project.sessions.map((session) => (
                              <li key={session.id} className="group relative">
                                <SessionRow
                                  session={session}
                                  selected={session.id === activeSessionId}
                                  onSelect={() => onSelectSession(session.id)}
                                />
                                <PinButton
                                  pinned={Boolean(session.pinnedAt)}
                                  name={session.title}
                                  onClick={() =>
                                    onPin(
                                      { kind: "session", id: session.id },
                                      !session.pinnedAt,
                                    )
                                  }
                                />
                              </li>
                            ))}
                          </ul>
                        ) : null}
                      </li>
                    );
                  })}
                </ul>
              )}
            </section>
          )}
        </div>
      </ScrollArea>
    </div>
  );
}

type PinnedItem =
  | { repo: BuildRepo; session?: undefined }
  | { session: BuildSession; repo?: undefined };

function SectionLabel({ children }: { children: ReactNode }) {
  return (
    <h2 className="mt-3.5 flex h-7 items-center px-2 text-sm text-subtle-foreground">
      {children}
    </h2>
  );
}

function SessionRow({
  session,
  selected,
  icon = false,
  projectName,
  onSelect,
}: {
  session: BuildSession;
  selected: boolean;
  /** Pinned and Latest threads carry a thread icon; tree rows are indented instead. */
  icon?: boolean;
  /** Shown after the title in the Latest list, which mixes projects. */
  projectName?: string;
  onSelect: () => void;
}) {
  const tone = statusTone(session.status);
  return (
    <button
      type="button"
      onClick={onSelect}
      aria-current={selected ? "page" : undefined}
      className={cn(
        rowClass,
        "aria-[current=page]:bg-sidebar-accent",
        !icon && "pl-8.5",
        // Keep the project name clear of the pin button.
        projectName && "pr-8",
      )}
    >
      {icon ? (
        <MessageCircle
          className={iconClass}
          strokeWidth={1.75}
          aria-hidden="true"
        />
      ) : null}
      <span className="min-w-0 flex-1 truncate">{session.title}</span>
      {projectName ? (
        <span className="max-w-24 shrink-0 truncate text-xs text-subtle-foreground">
          <span className="sr-only">, </span>
          {projectName}
        </span>
      ) : null}
      <span className="sr-only">, {statusLabel(session.status)}</span>
      {tone === "idle" ? null : (
        // A live state pulses (design.md Motion); the wrapper carries it.
        <span
          aria-hidden="true"
          className={cn(
            "flex shrink-0 group-focus-within:invisible group-hover:invisible",
            tone === "running" && "animate-live motion-reduce:animate-none",
          )}
        >
          <StatusDot status={tone} />
        </span>
      )}
    </button>
  );
}

/** Shown, and tappable, only while its row is hovered or focused, so a tap on a row never pins it. */
function PinButton({
  pinned,
  name,
  onClick,
}: {
  pinned: boolean;
  name: string;
  onClick: () => void;
}) {
  const Icon = pinned ? PinOff : Pin;
  return (
    <button
      type="button"
      aria-label={`${pinned ? "Unpin" : "Pin"} ${name}`}
      title={pinned ? "Unpin" : "Pin"}
      onClick={onClick}
      className="pointer-events-none absolute top-1/2 right-1.5 grid size-5.5 -translate-y-1/2 place-items-center rounded-sm text-icon opacity-0 outline-none group-focus-within:pointer-events-auto group-focus-within:opacity-100 group-hover:pointer-events-auto group-hover:opacity-100 hover:bg-sidebar-accent hover:text-foreground focus-visible:opacity-100 focus-visible:outline-2 focus-visible:outline-ring"
    >
      <Icon className="size-3.5" aria-hidden="true" />
    </button>
  );
}
