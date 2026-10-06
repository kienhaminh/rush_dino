import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import { Modal } from "../../components/Modal";
import { ErrorNotice } from "../../components/AsyncContent";
import { agentsApi, agentKeys } from "./api";

export function AgentEditor({ onClose }: { onClose: () => void }) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const mutation = useMutation({
    mutationFn: (form: FormData) =>
      agentsApi.create({
        name: String(form.get("name")).trim(),
        description: String(form.get("description")).trim(),
        systemPrompt: String(form.get("systemPrompt")).trim(),
        modelTier: String(form.get("modelTier")),
        create: true,
      }),
    onSuccess: async (agent) => {
      await client.invalidateQueries({ queryKey: agentKeys.all });
      onClose();
      navigate(`/agents/${encodeURIComponent(agent.id)}`);
    },
  });
  return (
    <Modal title="New agent" busy={mutation.isPending} onClose={onClose}>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          mutation.mutate(new FormData(event.currentTarget));
        }}
      >
        <label className="field">
          Agent ID
          <input
            name="name"
            required
            pattern="[a-z0-9][a-z0-9_-]*"
            placeholder="research-assistant"
            autoFocus
          />
          <small>Lowercase letters, numbers, hyphens and underscores.</small>
        </label>
        <label className="field">
          Description
          <input name="description" required />
        </label>
        <label className="field">
          Instructions
          <textarea name="systemPrompt" required rows={6} />
        </label>
        <label className="field">
          Model tier
          <select name="modelTier" defaultValue="balanced">
            <option value="fast">Fast</option>
            <option value="balanced">Balanced</option>
            <option value="deep">Deep</option>
          </select>
        </label>
        <ErrorNotice error={mutation.error} />
        <div className="dialog-actions">
          <button type="button" disabled={mutation.isPending} onClick={onClose}>
            Cancel
          </button>
          <button className="primary" disabled={mutation.isPending}>
            {mutation.isPending ? "Creating…" : "Create agent"}
          </button>
        </div>
      </form>
    </Modal>
  );
}
