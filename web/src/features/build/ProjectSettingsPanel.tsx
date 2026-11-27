import { useMemo, useState, type FormEvent, type ReactNode } from "react";
import { Plus, Sparkles } from "lucide-react";
import { QuietIcon } from "@/components/QuietIcon";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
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
import { FormField, InspectorRow, InspectorSection } from "./InspectorSection";
import { DispatchSwitch, ModeSwitch } from "./ModeSwitch";

function StatusLine({ text }: { text: string | null }) {
  return (
    <span
      role="status"
      aria-live="polite"
      className="min-w-0 flex-1 text-xs text-subtle-foreground"
    >
      {text}
    </span>
  );
}

/** The inspector's project half: its settings, then the bots assigned to it. */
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
  onSaveProject: (
    repoId: string,
    input: UpdateBuildRepoInput,
  ) => Promise<unknown>;
  savingProject: boolean;
  onSaveAssignments: (
    repoId: string,
    assignments: BuildProjectAssignmentInput[],
  ) => Promise<unknown>;
  savingAssignments: boolean;
  onBootstrapTeam: () => void;
  bootstrappingTeam: boolean;
}) {
  const bootstrap = !hasStarterRoles ? (
    <Button
      type="button"
      size="xs"
      variant="secondary"
      disabled={bootstrappingTeam}
      onClick={onBootstrapTeam}
    >
      <Sparkles />
      Create starter Build team
    </Button>
  ) : null;

  if (!project) {
    return (
      <>
        <InspectorSection label="Project">
          <InspectorRow>
            <span className="text-muted-foreground">
              Create or select a project on the left to set its instructions,
              default dispatch and assigned bots.
            </span>
          </InspectorRow>
        </InspectorSection>
        <InspectorSection label="Project bots" action={bootstrap}>
          <InspectorRow>
            <span className="text-muted-foreground">
              {agents.length === 0
                ? "No bots configured yet. Create the starter Build team to add build-architect, build-engineer and build-reviewer."
                : "Select a project to assign bots to it."}
            </span>
          </InspectorRow>
        </InspectorSection>
      </>
    );
  }

  return (
    <>
      <ProjectForm
        key={`settings-${project.id}`}
        project={project}
        saving={savingProject}
        onSave={(input) => onSaveProject(project.id, input)}
      />
      <AssignmentsForm
        key={`bots-${project.id}`}
        project={project}
        agents={agents}
        action={bootstrap}
        saving={savingAssignments}
        onSave={(assignments) => onSaveAssignments(project.id, assignments)}
      />
    </>
  );
}

function ProjectForm({
  project,
  saving,
  onSave,
}: {
  project: BuildRepo;
  saving: boolean;
  onSave: (input: UpdateBuildRepoInput) => Promise<unknown>;
}) {
  const [name, setName] = useState(project.name);
  const [description, setDescription] = useState(project.description);
  const [instructions, setInstructions] = useState(project.instructions);
  const [dispatchMode, setDispatchMode] = useState<BuildDispatchMode>(
    project.defaultDispatchMode,
  );
  const [executionMode, setExecutionMode] = useState<BuildExecutionMode>(
    project.defaultExecutionMode,
  );
  const [status, setStatus] = useState<string | null>(null);

  // New saved values (a save here or elsewhere) refresh the form; a refetch
  // that changes nothing keeps unsaved edits.
  const saved = JSON.stringify([
    project.name,
    project.description,
    project.instructions,
    project.defaultDispatchMode,
    project.defaultExecutionMode,
  ]);
  const [seen, setSeen] = useState(saved);
  if (seen !== saved) {
    setSeen(saved);
    setName(project.name);
    setDescription(project.description);
    setInstructions(project.instructions);
    setDispatchMode(project.defaultDispatchMode);
    setExecutionMode(project.defaultExecutionMode);
  }

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    try {
      await onSave({
        name: name.trim() || project.name,
        description: description.trim(),
        instructions: instructions.trim(),
        defaultDispatchMode: dispatchMode,
        defaultExecutionMode: executionMode,
      });
      setStatus("Project settings saved.");
    } catch {
      setStatus(null);
    }
  };

  return (
    <InspectorSection label="Project">
      <form onSubmit={submit} className="flex flex-col gap-3 px-3 py-2">
        <p
          className="truncate font-mono text-xs text-subtle-foreground"
          title={project.path}
        >
          {project.path} · {project.defaultBranch}
        </p>
        <FormField id="project-name-input" label="Project name">
          <Input
            id="project-name-input"
            required
            value={name}
            onChange={(event) => setName(event.target.value)}
          />
        </FormField>
        <FormField id="project-desc-input" label="Description">
          <Input
            id="project-desc-input"
            placeholder="Short summary of this codebase"
            value={description}
            onChange={(event) => setDescription(event.target.value)}
          />
        </FormField>
        <FormField id="project-instructions-input" label="Project instructions">
          <Textarea
            id="project-instructions-input"
            rows={3}
            placeholder="Architecture notes, build and test commands, or repo rules sent with every session turn…"
            value={instructions}
            onChange={(event) => setInstructions(event.target.value)}
          />
        </FormField>
        <div className="flex flex-col gap-1">
          <span className="text-xs text-muted-foreground">
            Default dispatch
          </span>
          <DispatchSwitch
            label="Default dispatch mode"
            mode={dispatchMode}
            onChange={setDispatchMode}
          />
        </div>
        <div className="flex flex-col gap-1">
          <span className="text-xs text-muted-foreground">
            Default execution
          </span>
          <ModeSwitch
            label="Default execution mode"
            mode={executionMode}
            onChange={setExecutionMode}
          />
        </div>
        <div className="flex items-center gap-2">
          <StatusLine text={status} />
          <Button type="submit" size="sm" variant="secondary" disabled={saving}>
            Save project
          </Button>
        </div>
      </form>
    </InspectorSection>
  );
}

function toDraft(project: BuildRepo): BuildProjectAssignmentInput[] {
  return project.assignments.map((item, idx) => ({
    agentId: item.agentId,
    roleLabel: item.roleLabel,
    responsibilities: item.responsibilities,
    fileScope: item.fileScope,
    autoRead: item.autoRead,
    priority: item.priority ?? idx,
  }));
}

function AssignmentsForm({
  project,
  agents,
  action,
  saving,
  onSave,
}: {
  project: BuildRepo;
  agents: Agent[];
  action: ReactNode;
  saving: boolean;
  onSave: (assignments: BuildProjectAssignmentInput[]) => Promise<unknown>;
}) {
  const [draft, setDraft] = useState(() => toDraft(project));
  const [pickerAgentId, setPickerAgentId] = useState("");
  const [status, setStatus] = useState<string | null>(null);

  const saved = JSON.stringify(project.assignments);
  const [seen, setSeen] = useState(saved);
  if (seen !== saved) {
    setSeen(saved);
    setDraft(toDraft(project));
  }

  const agentsById = useMemo(
    () => new Map(agents.map((agent) => [agent.id, agent])),
    [agents],
  );
  const available = useMemo(() => {
    const assigned = new Set(draft.map((item) => item.agentId));
    return agents.filter(
      (agent) => agent.id !== "main" && !assigned.has(agent.id),
    );
  }, [agents, draft]);
  // The picker falls back to the first bot still free to add.
  const picked = available.some((agent) => agent.id === pickerAgentId)
    ? pickerAgentId
    : (available[0]?.id ?? "");

  const update = (
    agentId: string,
    patch: Partial<BuildProjectAssignmentInput>,
  ) => {
    setDraft((prev) =>
      prev.map((entry) =>
        entry.agentId === agentId ? { ...entry, ...patch } : entry,
      ),
    );
    setStatus(null);
  };

  const add = () => {
    if (!picked) return;
    const agent = agentsById.get(picked);
    setDraft((prev) => [
      ...prev,
      {
        agentId: picked,
        roleLabel: agent?.name ?? picked,
        responsibilities: agent?.owns ?? agent?.description ?? "",
        fileScope: "",
        autoRead: true,
        priority: prev.length,
      },
    ]);
    setStatus(null);
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    try {
      await onSave(draft.map((item, idx) => ({ ...item, priority: idx })));
      setStatus("Project bot assignments saved.");
    } catch {
      setStatus(null);
    }
  };

  const pickerItems = available.map((agent) => ({
    value: agent.id,
    label: `${agent.name} (@${agent.id})`,
  }));

  return (
    <InspectorSection label="Project bots" action={action}>
      <form onSubmit={submit} className="flex flex-col gap-3 px-3 py-2">
        {draft.length === 0 ? (
          <p className="text-sm text-muted-foreground">
            No bots assigned to {project.name} yet. Add a bot below to give it a
            role and a file scope.
          </p>
        ) : (
          draft.map((item) => {
            const agent = agentsById.get(item.agentId);
            const name = agent?.name ?? item.agentId;
            return (
              <div
                key={item.agentId}
                className="flex flex-col gap-2 rounded-lg bg-background p-2.5"
              >
                <div className="flex items-center gap-2">
                  <AgentAvatar
                    id={item.agentId}
                    name={name}
                    avatar={agent?.avatar}
                    size={22}
                  />
                  <span className="min-w-0 truncate text-sm font-medium text-foreground">
                    {name}
                  </span>
                  <span className="min-w-0 flex-1 truncate font-mono text-xs text-subtle-foreground">
                    @{item.agentId}
                  </span>
                  <Button
                    type="button"
                    size="icon-xs"
                    variant="ghost"
                    aria-label={`Remove ${item.agentId} from project`}
                    onClick={() => {
                      setDraft((prev) =>
                        prev.filter((entry) => entry.agentId !== item.agentId),
                      );
                      setStatus(null);
                    }}
                  >
                    <QuietIcon name="close" />
                  </Button>
                </div>
                <FormField
                  id={`assign-role-${item.agentId}`}
                  label="Role label"
                >
                  <Input
                    id={`assign-role-${item.agentId}`}
                    placeholder="e.g. Backend Architect"
                    value={item.roleLabel}
                    onChange={(event) =>
                      update(item.agentId, { roleLabel: event.target.value })
                    }
                  />
                </FormField>
                <FormField
                  id={`assign-scope-${item.agentId}`}
                  label="File scope"
                >
                  <Input
                    id={`assign-scope-${item.agentId}`}
                    placeholder="e.g. crates/server/**, docs/**"
                    value={item.fileScope}
                    onChange={(event) =>
                      update(item.agentId, { fileScope: event.target.value })
                    }
                  />
                </FormField>
                <FormField
                  id={`assign-resp-${item.agentId}`}
                  label="Responsibilities"
                >
                  <Textarea
                    id={`assign-resp-${item.agentId}`}
                    rows={2}
                    placeholder="What this bot checks or owns in this project…"
                    value={item.responsibilities}
                    onChange={(event) =>
                      update(item.agentId, {
                        responsibilities: event.target.value,
                      })
                    }
                  />
                </FormField>
                <label className="flex cursor-pointer items-center gap-2 text-xs text-muted-foreground">
                  <Switch
                    aria-label={`Auto-read prompts for ${item.agentId}`}
                    checked={item.autoRead}
                    onCheckedChange={(checked) =>
                      update(item.agentId, { autoRead: checked })
                    }
                  />
                  <span>Auto-read prompts in Assigned bots mode</span>
                </label>
              </div>
            );
          })
        )}

        {available.length > 0 ? (
          <div className="flex items-end gap-2">
            <div className="flex min-w-0 flex-1 flex-col gap-1">
              <span className="text-xs text-muted-foreground">
                Add bot to project
              </span>
              <Select
                items={pickerItems}
                value={picked}
                onValueChange={(value) => {
                  if (typeof value === "string") setPickerAgentId(value);
                }}
              >
                <SelectTrigger
                  aria-label="Add bot to project"
                  className="w-full"
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent align="start" alignItemWithTrigger={false}>
                  <SelectGroup>
                    {pickerItems.map((item) => (
                      <SelectItem key={item.value} value={item.value}>
                        {item.label}
                      </SelectItem>
                    ))}
                  </SelectGroup>
                </SelectContent>
              </Select>
            </div>
            <Button
              type="button"
              size="sm"
              variant="ghost"
              onClick={add}
              disabled={!picked}
            >
              <Plus />
              Add bot
            </Button>
          </div>
        ) : agents.length === 0 ? (
          <p className="text-sm text-muted-foreground">
            No bots configured yet. Create the starter Build team to add
            build-architect, build-engineer and build-reviewer.
          </p>
        ) : null}

        <div className="flex items-center gap-2">
          <StatusLine text={status} />
          <Button type="submit" size="sm" variant="secondary" disabled={saving}>
            Save assignments
          </Button>
        </div>
      </form>
    </InspectorSection>
  );
}
