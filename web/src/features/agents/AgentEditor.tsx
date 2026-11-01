import { useId, useState } from "react";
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
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Textarea } from "@/components/ui/textarea";
import { Modal } from "../../components/Modal";
import { ErrorNotice } from "../../components/AsyncContent";
import { agentsApi, agentKeys } from "./api";

const modelTiers = [
  { value: "fast", label: "Fast" },
  { value: "balanced", label: "Balanced" },
  { value: "deep", label: "Deep" },
];

const agentIdPattern = /^[a-z0-9][a-z0-9_-]*$/;
const agentIdError =
  "Use lowercase letters, numbers, hyphens, or underscores. Start with a letter or number.";

export function AgentEditor({ onClose }: { onClose: () => void }) {
  const formId = useId();
  const client = useQueryClient();
  const navigate = useNavigate();
  const [nameError, setNameError] = useState<string | null>(null);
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
    <Modal
      title="New agent"
      busy={mutation.isPending}
      onClose={onClose}
      footer={
        <div className="flex flex-wrap justify-end gap-2">
          <Button
            type="button"
            variant="outline"
            disabled={mutation.isPending}
            onClick={onClose}
          >
            Cancel
          </Button>
          <Button type="submit" form={formId} disabled={mutation.isPending}>
            {mutation.isPending ? "Creating…" : "Create agent"}
          </Button>
        </div>
      }
    >
      <form
        id={formId}
        className="flex flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault();
          const form = new FormData(event.currentTarget);
          const name = String(form.get("name")).trim();
          if (!agentIdPattern.test(name)) {
            setNameError(agentIdError);
            const nameInput = event.currentTarget.elements.namedItem("name");
            if (nameInput instanceof HTMLInputElement) nameInput.focus();
            return;
          }
          setNameError(null);
          mutation.mutate(form);
        }}
      >
        <FieldGroup spacing="comfortable">
          <Field>
            <FieldLabel htmlFor="agent-name">Agent ID</FieldLabel>
            <Input
              id="agent-name"
              name="name"
              required
              placeholder="research-assistant"
              autoFocus
              aria-invalid={nameError ? true : undefined}
              aria-describedby={
                nameError
                  ? "agent-name-help agent-name-error"
                  : "agent-name-help"
              }
              onChange={(event) => {
                if (agentIdPattern.test(event.currentTarget.value.trim())) {
                  setNameError(null);
                }
              }}
            />
            <FieldDescription id="agent-name-help">
              Lowercase letters, numbers, hyphens and underscores.
            </FieldDescription>
            {nameError ? (
              <p
                className="text-xs text-destructive"
                id="agent-name-error"
                role="alert"
              >
                {nameError}
              </p>
            ) : null}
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
            <Select items={modelTiers} name="modelTier" defaultValue="balanced">
              <SelectTrigger id="agent-model-tier">
                <SelectValue />
              </SelectTrigger>
              <SelectContent align="start" alignItemWithTrigger={false}>
                <SelectGroup>
                  {modelTiers.map(({ value, label }) => (
                    <SelectItem key={value} value={value}>
                      {label}
                    </SelectItem>
                  ))}
                </SelectGroup>
              </SelectContent>
            </Select>
          </Field>
        </FieldGroup>
        <ErrorNotice error={mutation.error} />
      </form>
    </Modal>
  );
}
