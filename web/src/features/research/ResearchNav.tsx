import { useState, type FormEvent } from "react";
import { BookOpen, Cpu, Lock, Plus, Rows3 } from "lucide-react";
import { ErrorNotice } from "@/components/AsyncContent";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ScrollArea } from "@/components/ui/scroll-area";
import { StatusDot } from "@/components/ui/status-dot";
import { FormField } from "@/components/spaces/InspectorSection";
import type { ResearchExperiment, ResearchProject } from "./api";
import { experimentDot, experimentTree } from "./researchMeta";

export type ResearchView = "feed" | "compare" | "literature" | "compute";

function GroupLabel({ label, count }: { label: string; count?: number }) {
  return (
    <div className="flex h-7 items-center gap-2 px-2 text-xs font-medium text-subtle-foreground">
      <span className="min-w-0 flex-1 truncate">{label}</span>
      {count !== undefined ? (
        <span className="font-normal">{count}</span>
      ) : null}
    </div>
  );
}

/** A child sits 16 px further in than its parent, up to four levels. */
const DEPTH_INDENT = ["", "pl-4", "pl-8", "pl-12", "pl-16"];

const rowClass =
  "flex w-full min-w-0 items-center gap-2 rounded-md px-2 text-left text-sm text-muted-foreground transition-colors duration-(--motion-press) outline-none hover:bg-muted hover:text-foreground focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring aria-[current=true]:bg-sidebar-accent aria-[current=true]:text-foreground";

/** The left column: projects, the selected project's experiment tree and its tabs. */
export function ResearchNav({
  projects,
  project,
  experiments,
  activeExperimentId,
  view,
  onSelectProject,
  onSelectExperiment,
  onSelectView,
  onAddProject,
  addingProject,
  addProjectError,
  onNewExperiment,
}: {
  projects: ResearchProject[];
  project?: ResearchProject;
  experiments: ResearchExperiment[];
  activeExperimentId?: string;
  view: ResearchView;
  onSelectProject: (id: string) => void;
  onSelectExperiment: (id: string) => void;
  onSelectView: (view: ResearchView) => void;
  onAddProject: (input: { path: string; name?: string }) => Promise<unknown>;
  addingProject: boolean;
  addProjectError: unknown;
  onNewExperiment: () => void;
}) {
  const [adding, setAdding] = useState(false);
  const [path, setPath] = useState("");
  const [name, setName] = useState("");
  const tree = experimentTree(experiments);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!path.trim()) return;
    try {
      await onAddProject({
        path: path.trim(),
        name: name.trim() || undefined,
      });
      setAdding(false);
      setPath("");
      setName("");
    } catch {
      // The error shows under the form.
    }
  };

  return (
    <ScrollArea className="min-h-0 flex-1">
      <div className="flex flex-col gap-3 px-2 py-2.5">
        <div className="flex flex-col gap-0.5">
          <div className="flex items-center">
            <div className="flex-1">
              <GroupLabel label="Projects" count={projects.length} />
            </div>
            <Button
              variant="ghost"
              size="icon-xs"
              aria-label="Add project"
              aria-expanded={adding}
              onClick={() => setAdding((open) => !open)}
            >
              <Plus />
            </Button>
          </div>
          {adding ? (
            <form
              aria-label="Add project"
              className="flex flex-col gap-2 rounded-xl bg-item p-2.5"
              onSubmit={submit}
            >
              <FormField id="research-project-path" label="Folder">
                <Input
                  id="research-project-path"
                  value={path}
                  placeholder="~/research/oversight"
                  onChange={(event) => setPath(event.target.value)}
                />
              </FormField>
              <FormField id="research-project-name" label="Name (optional)">
                <Input
                  id="research-project-name"
                  value={name}
                  onChange={(event) => setName(event.target.value)}
                />
              </FormField>
              <ErrorNotice error={addProjectError} />
              <Button
                type="submit"
                size="sm"
                variant="secondary"
                disabled={addingProject || !path.trim()}
              >
                Add project
              </Button>
            </form>
          ) : null}
          {projects.length === 0 && !adding ? (
            <p className="px-2 py-1 text-sm text-muted-foreground">
              Add a project folder to start experimenting.
            </p>
          ) : null}
          {projects.map((item) => (
            <button
              key={item.id}
              type="button"
              className={`${rowClass} h-8`}
              aria-current={item.id === project?.id ? "true" : undefined}
              onClick={() => onSelectProject(item.id)}
            >
              <span className="min-w-0 flex-1 truncate">{item.name}</span>
              <span className="shrink-0 text-xs text-subtle-foreground">
                {item.experimentCount} exp
              </span>
            </button>
          ))}
        </div>

        {project ? (
          <>
            <div className="flex flex-col gap-0.5">
              <div className="flex items-center">
                <div className="min-w-0 flex-1">
                  <GroupLabel
                    label={`Experiment tree · ${project.name}`}
                    count={experiments.length}
                  />
                </div>
                <Button
                  variant="ghost"
                  size="icon-xs"
                  aria-label="New experiment"
                  onClick={onNewExperiment}
                >
                  <Plus />
                </Button>
              </div>
              {tree.length === 0 ? (
                <p className="px-2 py-1 text-sm text-muted-foreground">
                  No experiments yet. Start with a baseline.
                </p>
              ) : null}
              <ul className="flex flex-col gap-0.5" aria-label="Experiments">
                {tree.map(({ experiment, depth }) => (
                  <li
                    key={experiment.id}
                    className={DEPTH_INDENT[Math.min(depth, 4)]}
                  >
                    <button
                      type="button"
                      className={`${rowClass} items-start py-1.5`}
                      aria-current={
                        view === "feed" && experiment.id === activeExperimentId
                          ? "true"
                          : undefined
                      }
                      onClick={() => onSelectExperiment(experiment.id)}
                    >
                      <span
                        className={`mt-1.5 flex ${experiment.activeRunId ? "animate-live motion-reduce:animate-none" : ""}`}
                      >
                        <StatusDot status={experimentDot(experiment.status)} />
                      </span>
                      <span className="flex min-w-0 flex-1 flex-col">
                        <span className="truncate text-foreground">
                          {experiment.title}
                        </span>
                        {experiment.branchName ? (
                          <small className="truncate font-mono text-xs text-subtle-foreground">
                            {experiment.branchName}
                          </small>
                        ) : null}
                      </span>
                      {experiment.status === "frozen" ? (
                        <Lock
                          className="mt-1 size-3 shrink-0 text-subtle-foreground"
                          aria-label="Frozen"
                        />
                      ) : null}
                    </button>
                  </li>
                ))}
              </ul>
            </div>

            <div className="flex flex-col gap-0.5">
              <GroupLabel label="Project" />
              <ProjectTab
                icon={<Rows3 />}
                label="Compare runs"
                active={view === "compare"}
                onClick={() => onSelectView("compare")}
              />
              <ProjectTab
                icon={<BookOpen />}
                label="Literature"
                count={project.paperCount || undefined}
                active={view === "literature"}
                onClick={() => onSelectView("literature")}
              />
              <ProjectTab
                icon={<Cpu />}
                label="Compute"
                count={
                  project.liveRunCount
                    ? `${project.liveRunCount} live`
                    : undefined
                }
                active={view === "compute"}
                onClick={() => onSelectView("compute")}
              />
            </div>
          </>
        ) : null}
      </div>
    </ScrollArea>
  );
}

function ProjectTab({
  icon,
  label,
  count,
  active,
  onClick,
}: {
  icon: React.ReactNode;
  label: string;
  count?: number | string;
  active: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      className={`${rowClass} h-8 [&>svg]:size-4 [&>svg]:shrink-0 [&>svg]:text-icon`}
      aria-current={active ? "true" : undefined}
      onClick={onClick}
    >
      {icon}
      <span className="min-w-0 flex-1 truncate">{label}</span>
      {count !== undefined ? (
        <span className="shrink-0 text-xs text-subtle-foreground">{count}</span>
      ) : null}
    </button>
  );
}
