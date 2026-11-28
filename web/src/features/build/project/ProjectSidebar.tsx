import { useMemo, useRef, useState } from "react";
import { Check, ListFilter, Plus, Search, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import type { BuildRepo, BuildSession, CreateBuildRepoInput } from "../api";
import { statusTone } from "../buildMeta";
import { NewProjectDialog } from "./NewProjectDialog";
import { LatestSessionList } from "./LatestSessionList";
import { ProjectTreeList } from "./ProjectTreeList";
import { compareLatestSessions, type PinnedItem } from "./sidebarMeta";
import {
  PinButton,
  PinnedProjectRow,
  SectionLabel,
  SessionRow,
} from "./SidebarRows";

const iconClass = "size-4 shrink-0 text-muted-foreground";

/** Sessions whose project was removed sit under this pseudo project. */
const NO_PROJECT = "no-project";

type SidebarMode = "projects" | "latest";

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
                    <PinnedProjectRow
                      key={`repo-${item.repo.id}`}
                      repo={item.repo}
                      onSelect={() => {
                        if (item.repo!.id !== openKey) {
                          onSelectProject(item.repo!.id);
                        }
                      }}
                      onUnpin={() =>
                        onPin({ kind: "project", id: item.repo!.id }, false)
                      }
                    />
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
            <LatestSessionList
              items={latestShown}
              needle={needle}
              activeSessionId={activeSessionId}
              onSelectSession={onSelectSession}
              onPin={onPin}
            />
          ) : (
            <ProjectTreeList
              tree={tree}
              needle={needle}
              openKey={openKey}
              folded={folded}
              activeSessionId={activeSessionId}
              onToggleFold={setFolded}
              onSelectProject={onSelectProject}
              onSelectSession={onSelectSession}
              onPin={onPin}
              onOpenNewProject={() => setProjectFormOpen(true)}
            />
          )}
        </div>
      </ScrollArea>
    </div>
  );
}
