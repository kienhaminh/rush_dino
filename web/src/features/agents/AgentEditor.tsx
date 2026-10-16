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
import {
  NativeSelect,
  NativeSelectOption,
} from "@/components/ui/native-select";
import { Textarea } from "@/components/ui/textarea";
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
        className="flex flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault();
          mutation.mutate(new FormData(event.currentTarget));
        }}
      >
        <FieldGroup className="gap-4">
          <Field>
            <FieldLabel htmlFor="agent-name">Agent ID</FieldLabel>
            <Input
              id="agent-name"
              name="name"
              required
              pattern="[a-z0-9][a-z0-9_-]*"
              placeholder="research-assistant"
              autoFocus
            />
            <FieldDescription>
              Lowercase letters, numbers, hyphens and underscores.
            </FieldDescription>
          </Field>
          <Field>
            <FieldLabel htmlFor="agent-description">Description</FieldLabel>
            <Input id="agent-description" name="description" required />
          </Field>
          <Field>
            <FieldLabel htmlFor="agent-instructions">Instructions</FieldLabel>
            <Textarea
              id="agent-instructions"
              name="systemPrompt"
              required
              rows={6}
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="agent-model-tier">Model tier</FieldLabel>
            <NativeSelect
              id="agent-model-tier"
              name="modelTier"
              defaultValue="balanced"
            >
              <NativeSelectOption value="fast">Fast</NativeSelectOption>
              <NativeSelectOption value="balanced">Balanced</NativeSelectOption>
              <NativeSelectOption value="deep">Deep</NativeSelectOption>
            </NativeSelect>
          </Field>
        </FieldGroup>
        <ErrorNotice error={mutation.error} />
        <div className="flex justify-end gap-2">
          <Button
            type="button"
            variant="outline"
            disabled={mutation.isPending}
            onClick={onClose}
          >
            Cancel
          </Button>
          <Button type="submit" disabled={mutation.isPending}>
            {mutation.isPending ? "Creating…" : "Create agent"}
          </Button>
        </div>
      </form>
    </Modal>
  );
}
