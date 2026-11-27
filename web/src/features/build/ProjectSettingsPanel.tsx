import { useEffect, useMemo, useState, type FormEvent } from "react";
import { Bot, FolderGit2, Plus, Sparkles, Trash2 } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import type { Agent } from "@/features/agents/api";
import type {
  BuildDispatchMode,
  BuildExecutionMode,
  BuildProjectAssignmentInput,
  BuildRepo,
  UpdateBuildRepoInput,
} from "./api";

export function ProjectSettingsPanel({
  project,
  agents,
  hasStarterRoles,
  onSaveProject,
  savingProject,
  onSaveAssignments,
  savingAssignments,
  onBootstrapTeam,
  bootstrappingTeam,
}: {
  project?: BuildRepo;
  agents: Agent[];
  hasStarterRoles: boolean;
  onSaveProject: (repoId: string, input: UpdateBuildRepoInput) => Promise<unknown>;
  savingProject: boolean;
  onSaveAssignments: (
    repoId: string,
    assignments: BuildProjectAssignmentInput[],
  ) => Promise<unknown>;
  savingAssignments: boolean;
  onBootstrapTeam: () => void;
  bootstrappingTeam: boolean;
}) {
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [instructions, setInstructions] = useState("");
  const [defaultDispatchMode, setDefaultDispatchMode] =
    useState<BuildDispatchMode>("main_coordinator");
  const [defaultExecutionMode, setDefaultExecutionMode] =
    useState<BuildExecutionMode>("auto_run");
  const [projectStatusMsg, setProjectStatusMsg] = useState<string | null>(null);

  const [draftAssignments, setDraftAssignments] = useState<
    BuildProjectAssignmentInput[]
  >([]);
  const [pickerAgentId, setPickerAgentId] = useState("");
  const [assignmentStatusMsg, setAssignmentStatusMsg] = useState<string | null>(
    null,
  );

  useEffect(() => {
    if (!project) {
      setName("");
      setDescription("");
      setInstructions("");
      setDefaultDispatchMode("main_coordinator");
      setDefaultExecutionMode("auto_run");
      setDraftAssignments([]);
      return;
    }
    setName(project.name);
    setDescription(project.description);
    setInstructions(project.instructions);
    setDefaultDispatchMode(project.defaultDispatchMode);
    setDefaultExecutionMode(project.defaultExecutionMode);
    setDraftAssignments(
      project.assignments.map((item, idx) => ({
        agentId: item.agentId,
        roleLabel: item.roleLabel,
        responsibilities: item.responsibilities,
        fileScope: item.fileScope,
        autoRead: item.autoRead,
        priority: item.priority ?? idx,
      })),
    );
    setProjectStatusMsg(null);
    setAssignmentStatusMsg(null);
  }, [project]);

  const agentsById = useMemo(() => {
    const map = new Map<string, Agent>();
    for (const agent of agents) {
      map.set(agent.id, agent);
    }
    return map;
  }, [agents]);

  const availableBotsToAdd = useMemo(() => {
    const assigned = new Set(draftAssignments.map((item) => item.agentId));
    return agents.filter(
      (agent) => agent.id !== "main" && !assigned.has(agent.id),
    );
  }, [agents, draftAssignments]);

  useEffect(() => {
    const firstAvailable = availableBotsToAdd[0];
    if (
      firstAvailable &&
      !availableBotsToAdd.some((agent) => agent.id === pickerAgentId)
    ) {
      setPickerAgentId(firstAvailable.id);
    } else if (!firstAvailable) {
      setPickerAgentId("");
    }
  }, [availableBotsToAdd, pickerAgentId]);

  const handleProjectSubmit = async (event: FormEvent) => {
    event.preventDefault();
    if (!project) return;
    await onSaveProject(project.id, {
      name: name.trim() || project.name,
      description: description.trim(),
      instructions: instructions.trim(),
      defaultDispatchMode,
      defaultExecutionMode,
    });
    setProjectStatusMsg("Project settings saved.");
  };

  const handleAddBot = () => {
    if (!pickerAgentId) return;
    const picked = agentsById.get(pickerAgentId);
    setDraftAssignments((prev) => [
      ...prev,
      {
        agentId: pickerAgentId,
        roleLabel: picked?.name ?? pickerAgentId,
        responsibilities: picked?.owns ?? picked?.description ?? "",
        fileScope: "",
        autoRead: true,
        priority: prev.length,
      },
    ]);
    setAssignmentStatusMsg(null);
  };

  const handleAssignmentsSubmit = async (event: FormEvent) => {
    event.preventDefault();
    if (!project) return;
    await onSaveAssignments(
      project.id,
      draftAssignments.map((item, idx) => ({ ...item, priority: idx })),
    );
    setAssignmentStatusMsg("Project bot assignments saved.");
  };

  if (!project) {
    return (
      <Card>
        <CardHeader>
          <CardTitle>
            <span className="inline-flex items-center gap-2">
              <FolderGit2 className="size-4 text-muted-foreground" />
              Project Configuration
            </span>
          </CardTitle>
        </CardHeader>
        <CardContent>
          <p className="text-xs text-muted-foreground">
            Create or select a Project on the left to configure instructions,
            default dispatch behavior, and assigned bots.
          </p>
        </CardContent>
      </Card>
    );
  }

  return (
    <>
      <Card>
        <CardHeader>
          <div className="flex items-center justify-between gap-2">
            <CardTitle>
              <span className="inline-flex items-center gap-2">
                <FolderGit2 className="size-4 text-muted-foreground" />
                Project Settings
              </span>
            </CardTitle>
            <Badge variant="outline">{project.defaultBranch}</Badge>
          </div>
        </CardHeader>
        <CardContent>
          <form onSubmit={handleProjectSubmit} className="flex flex-col gap-3 text-xs">
            <div className="truncate font-mono text-[11px] text-muted-foreground">
              {project.path}
            </div>
            <div className="flex flex-col gap-1">
              <label htmlFor="project-name-input" className="font-medium">
                Project name
              </label>
              <Input
                id="project-name-input"
                value={name}
                onChange={(e) => setName(e.target.value)}
                required
              />
            </div>
            <div className="flex flex-col gap-1">
              <label htmlFor="project-desc-input" className="font-medium">
                Description
              </label>
              <Input
                id="project-desc-input"
                placeholder="Short summary of this codebase"
                value={description}
                onChange={(e) => setDescription(e.target.value)}
              />
            </div>
            <div className="flex flex-col gap-1">
              <label htmlFor="project-instructions-input" className="font-medium">
                Project instructions
              </label>
              <Textarea
                id="project-instructions-input"
                rows={3}
                placeholder="Shared architecture notes, build/test commands, or repo rules sent with every session turn..."
                value={instructions}
                onChange={(e) => setInstructions(e.target.value)}
              />
            </div>

            <fieldset className="flex flex-col gap-1.5">
              <legend className="font-medium">Default dispatch mode</legend>
              <label className="inline-flex cursor-pointer items-center gap-2">
                <input
                  type="radio"
                  name={`project-dispatch-${project.id}`}
                  value="main_coordinator"
                  checked={defaultDispatchMode === "main_coordinator"}
                  onChange={() => setDefaultDispatchMode("main_coordinator")}
                />
                <span>Main delegates (Dino reads & splits work)</span>
              </label>
              <label className="inline-flex cursor-pointer items-center gap-2">
                <input
                  type="radio"
                  name={`project-dispatch-${project.id}`}
                  value="assigned_bots"
                  checked={defaultDispatchMode === "assigned_bots"}
                  onChange={() => setDefaultDispatchMode("assigned_bots")}
                />
                <span>Assigned bots auto-read (direct parallel inbox)</span>
              </label>
            </fieldset>

            <fieldset className="flex flex-col gap-1.5">
              <legend className="font-medium">Default execution mode</legend>
              <div className="flex flex-wrap gap-3">
                <label className="inline-flex cursor-pointer items-center gap-1.5">
                  <input
                    type="radio"
                    name={`project-exec-${project.id}`}
                    value="auto_run"
                    checked={defaultExecutionMode === "auto_run"}
                    onChange={() => setDefaultExecutionMode("auto_run")}
                  />
                  <span>Auto-run</span>
                </label>
                <label className="inline-flex cursor-pointer items-center gap-1.5">
                  <input
                    type="radio"
                    name={`project-exec-${project.id}`}
                    value="confirm_plan"
                    checked={defaultExecutionMode === "confirm_plan"}
                    onChange={() => setDefaultExecutionMode("confirm_plan")}
                  />
                  <span>Review plan first</span>
                </label>
              </div>
            </fieldset>

            <div className="flex items-center justify-between gap-2">
              <span
                role="status"
                aria-live="polite"
                className="text-[11px] text-muted-foreground"
              >
                {projectStatusMsg}
              </span>
              <Button type="submit" size="xs" disabled={savingProject}>
                Save project
              </Button>
            </div>
          </form>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <CardTitle>
              <span className="inline-flex items-center gap-2">
                <Bot className="size-4 text-muted-foreground" />
                Assigned Project Bots
              </span>
            </CardTitle>
            {!hasStarterRoles ? (
              <Button
                type="button"
                size="xs"
                variant="outline"
                disabled={bootstrappingTeam}
                onClick={onBootstrapTeam}
              >
                <Sparkles className="size-3" />
                Create starter Build team
              </Button>
            ) : null}
          </div>
        </CardHeader>
        <CardContent>
          <form
            onSubmit={handleAssignmentsSubmit}
            className="flex flex-col gap-3 text-xs"
          >
            {draftAssignments.length === 0 ? (
              <p className="text-muted-foreground">
                No bots assigned to {project.name} yet. Add peer bots below to
                define their roles and file scopes.
              </p>
            ) : (
              draftAssignments.map((item, idx) => {
                const agent = agentsById.get(item.agentId);
                return (
                  <div
                    key={item.agentId}
                    className="flex flex-col gap-2 rounded-md border border-border p-2.5"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex items-center gap-2">
                        <AgentAvatar
                          id={item.agentId}
                          name={agent?.name ?? item.agentId}
                          avatar={agent?.avatar}
                          size={22}
                        />
                        <span className="font-medium text-foreground">
                          {agent?.name ?? item.agentId}
                        </span>
                        <span className="font-mono text-[11px] text-muted-foreground">
                          @{item.agentId}
                        </span>
                      </div>
                      <Button
                        type="button"
                        size="xs"
                        variant="ghost"
                        aria-label={`Remove ${item.agentId} from project`}
                        onClick={() =>
                          setDraftAssignments((prev) =>
                            prev.filter((entry) => entry.agentId !== item.agentId),
                          )
                        }
                      >
                        <Trash2 className="size-3.5" />
                      </Button>
                    </div>

                    <div className="flex flex-col gap-1">
                      <label
                        htmlFor={`assign-role-${item.agentId}`}
                        className="text-[11px] font-medium"
                      >
                        Role label
                      </label>
                      <Input
                        id={`assign-role-${item.agentId}`}
                        placeholder="e.g. Backend Architect"
                        value={item.roleLabel}
                        onChange={(e) =>
                          setDraftAssignments((prev) =>
                            prev.map((entry, i) =>
                              i === idx
                                ? { ...entry, roleLabel: e.target.value }
                                : entry,
                            ),
                          )
                        }
                      />
                    </div>

                    <div className="flex flex-col gap-1">
                      <label
                        htmlFor={`assign-scope-${item.agentId}`}
                        className="text-[11px] font-medium"
                      >
                        File scope
                      </label>
                      <Input
                        id={`assign-scope-${item.agentId}`}
                        placeholder="e.g. crates/server/**, docs/**"
                        value={item.fileScope}
                        onChange={(e) =>
                          setDraftAssignments((prev) =>
                            prev.map((entry, i) =>
                              i === idx
                                ? { ...entry, fileScope: e.target.value }
                                : entry,
                            ),
                          )
                        }
                      />
                    </div>

                    <div className="flex flex-col gap-1">
                      <label
                        htmlFor={`assign-resp-${item.agentId}`}
                        className="text-[11px] font-medium"
                      >
                        Responsibilities
                      </label>
                      <Textarea
                        id={`assign-resp-${item.agentId}`}
                        rows={2}
                        placeholder="What this bot checks or owns in this project..."
                        value={item.responsibilities}
                        onChange={(e) =>
                          setDraftAssignments((prev) =>
                            prev.map((entry, i) =>
                              i === idx
                                ? { ...entry, responsibilities: e.target.value }
                                : entry,
                            ),
                          )
                        }
                      />
                    </div>

                    <label
                      htmlFor={`assign-autoread-${item.agentId}`}
                      className="inline-flex cursor-pointer items-center gap-2 text-[11px]"
                    >
                      <input
                        id={`assign-autoread-${item.agentId}`}
                        type="checkbox"
                        checked={item.autoRead}
                        onChange={(e) =>
                          setDraftAssignments((prev) =>
                            prev.map((entry, i) =>
                              i === idx
                                ? { ...entry, autoRead: e.target.checked }
                                : entry,
                            ),
                          )
                        }
                      />
                      <span>Auto-read prompts in Assigned Bots mode</span>
                    </label>
                  </div>
                );
              })
            )}

            {availableBotsToAdd.length > 0 ? (
              <div className="flex items-end gap-2">
                <div className="flex min-w-0 flex-1 flex-col gap-1">
                  <label htmlFor="assign-bot-picker" className="font-medium">
                    Add bot to project
                  </label>
                  <select
                    id="assign-bot-picker"
                    className="h-8 rounded-md border border-input bg-background px-2 text-xs outline-none focus-visible:border-ring"
                    value={pickerAgentId}
                    onChange={(e) => setPickerAgentId(e.target.value)}
                  >
                    {availableBotsToAdd.map((agent) => (
                      <option key={agent.id} value={agent.id}>
                        {agent.name} (@{agent.id})
                      </option>
                    ))}
                  </select>
                </div>
                <Button
                  type="button"
                  size="xs"
                  variant="outline"
                  onClick={handleAddBot}
                  disabled={!pickerAgentId}
                >
                  <Plus className="size-3" />
                  Add bot
                </Button>
              </div>
            ) : agents.length === 0 ? (
              <p className="text-muted-foreground">
                No bots configured yet. Click Create starter Build team to
                provision build-architect, build-engineer, and build-reviewer.
              </p>
            ) : null}

            <div className="flex items-center justify-between gap-2">
              <span
                role="status"
                aria-live="polite"
                className="text-[11px] text-muted-foreground"
              >
                {assignmentStatusMsg}
              </span>
              <Button type="submit" size="xs" disabled={savingAssignments}>
                Save assignments
              </Button>
            </div>
          </form>
        </CardContent>
      </Card>
    </>
  );
}
