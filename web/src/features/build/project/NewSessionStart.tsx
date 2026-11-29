import { Check, ChevronDown, Folder, FolderPlus, Laptop } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { cn } from "@/lib/utils";
import type { BuildRepo } from "../api";

/** How many projects the new session screen lists. */
const RECENT_LIMIT = 8;

/** Most recently updated first; ties keep the server's order. */
function recentProjects(repos: BuildRepo[]): BuildRepo[] {
  return [...repos]
    .sort((a, b) => b.updatedAt.localeCompare(a.updatedAt))
    .slice(0, RECENT_LIMIT);
}

const rowClass =
  "flex h-8.5 w-full min-w-0 items-center gap-2.5 px-3 text-left text-sm text-foreground outline-none transition-colors duration-(--motion-press) hover:bg-muted hover:duration-0 focus-visible:bg-muted";
const iconClass = "size-4 shrink-0 text-muted-foreground";

/** The center of an empty thread: pick a recent project, see where it runs, or add a folder. */
export function NewSessionStart({
  repos,
  selectedId,
  onPick,
  onChooseFolder,
}: {
  repos: BuildRepo[];
  selectedId?: string;
  onPick: (projectId: string) => void;
  onChooseFolder: () => void;
}) {
  const recent = recentProjects(repos);
  return (
    <section
      aria-label="New session"
      className="mx-auto flex w-full max-w-80 flex-col gap-2.5 py-16"
    >
      <div className="overflow-hidden rounded-xl border border-hair bg-card">
        {recent.length === 0 ? (
          <p className="px-3 py-2.5 text-sm text-muted-foreground">
            No projects yet. Choose a folder to start.
          </p>
        ) : (
          <ul aria-label="Recent projects" className="flex flex-col py-1">
            {recent.map((repo) => {
              const selected = repo.id === selectedId;
              return (
                <li key={repo.id}>
                  <button
                    type="button"
                    aria-pressed={selected}
                    title={repo.path}
                    className={cn(rowClass, selected && "bg-muted")}
                    onClick={() => onPick(repo.id)}
                  >
                    <Folder
                      className={iconClass}
                      strokeWidth={1.75}
                      aria-hidden="true"
                    />
                    <span className="min-w-0 flex-1 truncate">{repo.name}</span>
                    {selected ? (
                      <Check className={iconClass} aria-hidden="true" />
                    ) : null}
                  </button>
                </li>
              );
            })}
          </ul>
        )}
        <p
          aria-label="Environment"
          className="flex h-10 items-center gap-2.5 border-t border-hair px-3 text-sm text-muted-foreground"
        >
          <Laptop className={iconClass} strokeWidth={1.75} aria-hidden="true" />
          This computer
        </p>
      </div>
      <button
        type="button"
        aria-haspopup="dialog"
        className={cn(rowClass, "h-10 rounded-xl border border-hair bg-card")}
        onClick={onChooseFolder}
      >
        <FolderPlus className={iconClass} strokeWidth={1.75} aria-hidden="true" />
        Choose a folder to work in
      </button>
    </section>
  );
}

/** The composer's project chip: shows the picked project and switches it. */
export function ProjectChip({
  repos,
  selected,
  onPick,
  onChooseFolder,
}: {
  repos: BuildRepo[];
  selected?: BuildRepo;
  onPick: (projectId: string) => void;
  onChooseFolder: () => void;
}) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <Button
            type="button"
            size="sm"
            variant="ghost"
            aria-label={selected ? `Project: ${selected.name}` : "Choose project"}
            className="max-w-56"
          />
        }
      >
        <Folder strokeWidth={1.75} aria-hidden="true" />
        <span className="min-w-0 truncate">
          {selected?.name ?? "Choose folder"}
        </span>
        <ChevronDown aria-hidden="true" />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" side="top" className="min-w-52">
        {recentProjects(repos).map((repo) => (
          <DropdownMenuItem key={repo.id} onClick={() => onPick(repo.id)}>
            <Folder strokeWidth={1.75} aria-hidden="true" />
            <span className="min-w-0 flex-1 truncate">{repo.name}</span>
            {repo.id === selected?.id ? <Check aria-hidden="true" /> : null}
          </DropdownMenuItem>
        ))}
        <DropdownMenuItem onClick={onChooseFolder}>
          <FolderPlus strokeWidth={1.75} aria-hidden="true" />
          <span className="min-w-0 flex-1">Choose a folder…</span>
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
