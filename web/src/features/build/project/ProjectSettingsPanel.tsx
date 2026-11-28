import { useState, type FormEvent } from "react";
import { Sparkles } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import type { BuildRepo, UpdateBuildRepoInput } from "../api";
import { FormField, InspectorRow, InspectorSection } from "@/components/spaces/InspectorSection";

export function ProjectSettingsPanel({
  project,
  hasStarterRoles,
  onSaveProject,
  savingProject,
  onBootstrapTeam,
  bootstrappingTeam,
}: {
  project?: BuildRepo;
  hasStarterRoles: boolean;
  onSaveProject: (
    repoId: string,
    input: UpdateBuildRepoInput,
  ) => Promise<unknown>;
  savingProject: boolean;
  onBootstrapTeam: () => void;
  bootstrappingTeam: boolean;
}) {
  return (
    <>
      <InspectorSection label="Project">
        {project ? (
          <ProjectForm
            key={project.id}
            project={project}
            saving={savingProject}
            onSave={(input) => onSaveProject(project.id, input)}
          />
        ) : (
          <InspectorRow>
            <span className="text-muted-foreground">
              Add or select a project to view its folder.
            </span>
          </InspectorRow>
        )}
      </InspectorSection>
      {!hasStarterRoles ? (
        <InspectorSection
          label="Build team"
          action={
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
          }
        >
          <InspectorRow>
            <span className="text-muted-foreground">
              Add an architect, engineer, and reviewer for Main to delegate to.
            </span>
          </InspectorRow>
        </InspectorSection>
      ) : null}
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
  const [savedName, setSavedName] = useState(project.name);
  const [status, setStatus] = useState<string | null>(null);

  if (savedName !== project.name) {
    setSavedName(project.name);
    setName(project.name);
  }

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!name.trim()) return;
    try {
      await onSave({ name: name.trim() });
      setStatus("Project name saved.");
    } catch {
      setStatus(null);
    }
  };

  return (
    <form onSubmit={submit} className="flex flex-col gap-3 px-3 py-2">
      <dl className="flex flex-col gap-1 text-xs text-subtle-foreground">
        <dt>Project folder</dt>
        <dd className="break-all font-mono">{project.path}</dd>
        {project.sourceUrl ? (
          <>
            <dt>Source URL</dt>
            <dd className="break-all font-mono">{project.sourceUrl}</dd>
          </>
        ) : null}
      </dl>
      <FormField id="project-name-input" label="Project name">
        <Input
          id="project-name-input"
          required
          value={name}
          onChange={(event) => setName(event.target.value)}
        />
      </FormField>
      <div className="flex items-center gap-2">
        <span
          role="status"
          className="min-w-0 flex-1 text-xs text-subtle-foreground"
        >
          {status}
        </span>
        <Button
          type="submit"
          size="sm"
          variant="secondary"
          disabled={saving || !name.trim()}
        >
          Save project
        </Button>
      </div>
    </form>
  );
}
