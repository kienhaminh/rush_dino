import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import { Modal } from "../../components/Modal";
import { ErrorNotice } from "../../components/AsyncContent";
import { projectKeys, projectsApi } from "./api";
import type { Project } from "./api";

export function ProjectEditor({
  project,
  onClose,
}: {
  project?: Project;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const mutation = useMutation({
    mutationFn: async (form: FormData) => {
      const cap = String(form.get("dailyUsdCap")).trim();
      const input = {
        name: String(form.get("name")).trim(),
        description: String(form.get("description")).trim(),
        path: String(form.get("path")).trim(),
        dailyUsdCap: cap === "" ? null : Number(cap),
      };
      return project
        ? projectsApi.update(project.id, input)
        : projectsApi.create(input);
    },
    onSuccess: async (result) => {
      await client.invalidateQueries({ queryKey: projectKeys.all });
      onClose();
      navigate(`/projects/${encodeURIComponent(result.id)}`);
    },
  });
  return (
    <Modal
      title={project ? "Edit project" : "New project"}
      busy={mutation.isPending}
      onClose={onClose}
    >
      <form
        onSubmit={(event) => {
          event.preventDefault();
          mutation.mutate(new FormData(event.currentTarget));
        }}
      >
        <label className="field">
          Name
          <input
            name="name"
            defaultValue={project?.name}
            required
            maxLength={200}
            autoFocus
          />
        </label>
        <label className="field">
          Description
          <textarea
            name="description"
            defaultValue={project?.description}
            rows={3}
          />
        </label>
        <label className="field">
          Workspace path
          <input
            name="path"
            defaultValue={project?.path}
            placeholder="/absolute/path/to/project"
          />
          <small>Enter a path on the machine running RushDino.</small>
        </label>
        <label className="field">
          Daily spend cap (USD)
          <input
            type="number"
            name="dailyUsdCap"
            defaultValue={project?.dailyUsdCap ?? ""}
            min="0"
            step="0.01"
            placeholder="Use global project limit"
          />
        </label>
        <ErrorNotice error={mutation.error} />
        <div className="dialog-actions">
          <button type="button" disabled={mutation.isPending} onClick={onClose}>
            Cancel
          </button>
          <button className="primary" disabled={mutation.isPending}>
            {mutation.isPending
              ? "Saving…"
              : project
                ? "Save changes"
                : "Create project"}
          </button>
        </div>
      </form>
    </Modal>
  );
}
