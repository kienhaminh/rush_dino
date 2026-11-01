import { useId, useRef, type RefObject } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import { Button } from "@/components/ui/button";
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { Modal } from "../../components/Modal";
import { ErrorNotice } from "../../components/AsyncContent";
import { projectKeys, projectsApi } from "./api";
import type { Project } from "./api";

export function ProjectEditor({
  project,
  onClose,
  onDelete,
  returnFocusRef,
}: {
  project?: Project;
  onClose: () => void;
  onDelete?: () => void;
  returnFocusRef?: RefObject<HTMLButtonElement | null>;
}) {
  const formId = useId();
  const transferringFocus = useRef(false);
  const client = useQueryClient();
  const navigate = useNavigate();
  const mutation = useMutation({
    mutationFn: async (form: FormData) => {
      const input = {
        name: String(form.get("name")).trim(),
        description: String(form.get("description")).trim(),
        path: String(form.get("path")).trim(),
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
      finalFocus={() =>
        transferringFocus.current ? false : (returnFocusRef?.current ?? true)
      }
      footer={
        <div className="flex flex-wrap items-center justify-between gap-3">
          {onDelete ? (
            <Button
              type="button"
              variant="destructive"
              disabled={mutation.isPending}
              onClick={() => {
                transferringFocus.current = true;
                onDelete();
              }}
            >
              Delete project…
            </Button>
          ) : null}
          <div className="ml-auto flex flex-wrap justify-end gap-2">
            <Button
              type="button"
              variant="outline"
              disabled={mutation.isPending}
              onClick={onClose}
            >
              Cancel
            </Button>
            <Button type="submit" form={formId} disabled={mutation.isPending}>
              {mutation.isPending
                ? "Saving…"
                : project
                  ? "Save changes"
                  : "Create project"}
            </Button>
          </div>
        </div>
      }
    >
      <form
        id={formId}
        className="flex flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault();
          mutation.mutate(new FormData(event.currentTarget));
        }}
      >
        <FieldGroup spacing="comfortable">
          <Field>
            <FieldLabel htmlFor="project-name">Name</FieldLabel>
            <Input
              id="project-name"
              name="name"
              defaultValue={project?.name}
              required
              maxLength={200}
              autoFocus
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="project-description">Description</FieldLabel>
            <Textarea
              id="project-description"
              name="description"
              defaultValue={project?.description}
              rows={3}
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="project-path">Workspace path</FieldLabel>
            <Input
              id="project-path"
              name="path"
              defaultValue={project?.path}
              placeholder="/absolute/path/to/project"
            />
            <FieldDescription>
              Enter an existing absolute folder path on the machine running
              RushDino, or leave it empty. Markdown files in this folder appear
              in Library automatically. Files stay in your project.
            </FieldDescription>
          </Field>
        </FieldGroup>
        <ErrorNotice error={mutation.error} />
      </form>
    </Modal>
  );
}
