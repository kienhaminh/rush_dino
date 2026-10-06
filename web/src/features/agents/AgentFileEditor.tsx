import { useMutation, useQueryClient } from "@tanstack/react-query";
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
    >
      <form
        onSubmit={(event) => {
          event.preventDefault();
          mutation.mutate(
            String(new FormData(event.currentTarget).get("content")),
          );
        }}
      >
        <label className="field">
          Content
          <textarea
            className="code-editor"
            name="content"
            defaultValue={file.content}
            rows={16}
            spellCheck={false}
            autoFocus
          />
        </label>
        <ErrorNotice error={mutation.error} />
        <div className="dialog-actions">
          <button type="button" onClick={onClose} disabled={mutation.isPending}>
            Cancel
          </button>
          <button className="primary" disabled={mutation.isPending}>
            {mutation.isPending ? "Saving…" : "Save file"}
          </button>
        </div>
      </form>
    </Modal>
  );
}
