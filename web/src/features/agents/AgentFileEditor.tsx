import { useId } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Textarea } from "@/components/ui/textarea";
import { Modal } from "../../components/Modal";
import { ErrorNotice } from "../../components/AsyncContent";
import { agentsApi, agentKeys } from "./api";
import type { AgentFile } from "./api";

export function AgentFileEditor({
  agentId,
  file,
  onClose,
}: {
  agentId: string;
  file: AgentFile;
  onClose: () => void;
}) {
  const formId = useId();
  const client = useQueryClient();
  const mutation = useMutation({
    mutationFn: (content: string) =>
      agentsApi.saveFile(agentId, file.name, content),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: agentKeys.all });
      onClose();
    },
  });
  return (
    <Modal
      title={`Edit ${file.name}`}
      busy={mutation.isPending}
      onClose={onClose}
      footer={
        <div className="flex flex-wrap justify-end gap-2">
          <Button
            type="button"
            variant="outline"
            onClick={onClose}
            disabled={mutation.isPending}
          >
            Cancel
          </Button>
          <Button type="submit" form={formId} disabled={mutation.isPending}>
            {mutation.isPending ? "Saving…" : "Save file"}
          </Button>
        </div>
      }
    >
      <form
        id={formId}
        className="flex flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault();
          mutation.mutate(
            String(new FormData(event.currentTarget).get("content")),
          );
        }}
      >
        <FieldGroup>
          <Field>
            <FieldLabel htmlFor="agent-file-content">Content</FieldLabel>
            <Textarea
              id="agent-file-content"
              className="min-h-80"
              variant="code"
              name="content"
              defaultValue={file.content}
              rows={16}
              spellCheck={false}
              autoFocus
            />
          </Field>
        </FieldGroup>
        <ErrorNotice error={mutation.error} />
      </form>
    </Modal>
  );
}
