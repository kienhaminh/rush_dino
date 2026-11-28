import { Folder, FolderOpen, Plus } from "lucide-react";
import { Button } from "@/components/ui/button";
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
  folded,
  activeSessionId,
  onToggleFold,
  onSelectProject,
  onSelectSession,
  onPin,
  onOpenNewProject,
}: {
  tree: ProjectTreeNode[];
  needle: string;
  openKey?: string;
  folded: string | null;
  activeSessionId?: string;
  onToggleFold: (id: string | null) => void;
  onSelectProject: (projectId: string) => void;
  onSelectSession: (sessionId: string) => void;
  onPin: (target: { kind: "project" | "session"; id: string }, pinned: boolean) => void;
  onOpenNewProject: () => void;
}) {
  return (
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
          onClick={onOpenNewProject}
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
                        onToggleFold(expanded ? project.id : null);
                        return;
                      }
                      onToggleFold(null);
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
  );
}
