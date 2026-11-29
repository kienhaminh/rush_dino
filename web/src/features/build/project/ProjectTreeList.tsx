import { Folder, FolderOpen } from "lucide-react";
import { cn } from "@/lib/utils";
import type { BuildRepo, BuildSession } from "../api";
import { PinButton, SessionRow } from "./SidebarRows";

const rowClass =
  "flex h-7.5 w-full min-w-0 items-center gap-2.5 rounded-lg px-2 text-left text-sm text-foreground transition-colors duration-(--motion-press) outline-none hover:bg-muted hover:duration-0 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring";
const iconClass = "size-4 shrink-0 text-muted-foreground";

export type ProjectTreeNode = {
  id: string;
  name: string;
  repo: BuildRepo | undefined;
  sessions: BuildSession[];
};

export function ProjectTreeList({
  tree,
  needle,
  openKey,
  expandedByProject,
  activeSessionId,
  onToggleProject,
  onSelectSession,
  onPin,
}: {
  tree: ProjectTreeNode[];
  needle: string;
  openKey?: string;
  expandedByProject: Record<string, boolean>;
  activeSessionId?: string;
  onToggleProject: (projectId: string, currentlyExpanded: boolean) => void;
  onSelectSession: (sessionId: string) => void;
  onPin: (target: { kind: "project" | "session"; id: string }, pinned: boolean) => void;
}) {
  return (
    <section aria-label="Projects" className="flex flex-col">
      <div className="mt-3.5 flex h-7 items-center gap-2 pr-1 pl-2">
        <h2 className="min-w-0 flex-1 truncate text-sm text-subtle-foreground">
          Projects
        </h2>
      </div>
      {tree.length === 0 ? (
        <p className="px-2 py-1.5 text-sm text-muted-foreground">
          {needle
            ? "No project or thread matches."
            : "Add a project folder with New thread."}
        </p>
      ) : (
        <ul className="flex flex-col">
          {tree.map((project) => {
            const expanded = needle
              ? true
              : (expandedByProject[project.id] ?? project.id === openKey);
            const FolderIcon = expanded ? FolderOpen : Folder;
            return (
              <li key={project.id} className="flex flex-col">
                <div className="group relative">
                  <button
                    type="button"
                    aria-expanded={expanded}
                    className={cn(rowClass, project.repo && "pr-8")}
                    onClick={() => onToggleProject(project.id, expanded)}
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
  );
}
