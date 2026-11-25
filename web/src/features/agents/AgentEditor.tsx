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
import { Textarea } from "@/components/ui/textarea";
import { Modal } from "../../components/Modal";
import { ErrorNotice } from "../../components/AsyncContent";
import { agentsApi, agentKeys } from "./api";
import type { Agent, OversightLevel } from "./api";

const selectClassName =
  "h-8 w-full rounded-md border border-input bg-transparent px-2.5 text-sm outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50";

export function AgentEditor({
  agent,
  onClose,
}: {
  agent?: Agent;
  onClose: () => void;
}) {
  const isEditing = Boolean(agent);
  const isMain = agent?.id === "main";
  const formId = useId();
  const client = useQueryClient();
  const navigate = useNavigate();
  const [nameError, setNameError] = useState<string | null>(null);
  const mutation = useMutation({
    mutationFn: (form: FormData) => {
      const oversightRaw = String(form.get("oversight") ?? "review").trim();
      const modelRaw = form.get("model");
      const modelValue =
        typeof modelRaw === "string" ? modelRaw.trim() : undefined;
      const modelTierRaw = String(form.get("modelTier") ?? "").trim();
      const displayNameRaw = String(form.get("displayName") ?? "").trim();
      const rulesRaw = String(form.get("rules") ?? "").trim();
      const ownsRaw = String(form.get("owns") ?? "").trim();
      const antiJobsRaw = String(form.get("antiJobs") ?? "").trim();
      const proofRaw = String(form.get("proofRequirements") ?? "").trim();
      const temperamentRaw = String(form.get("temperament") ?? "").trim();
      const rawName = String(form.get("name") ?? "").trim();
      return agentsApi.create({
        name: agent ? agent.id : rawName,
        displayName: agent
          ? displayNameRaw || undefined
          : rawName || undefined,
        description: String(form.get("description") ?? "").trim(),
        systemPrompt: String(form.get("systemPrompt") ?? "").trim(),
        rules: rulesRaw,
        owns: ownsRaw || undefined,
        antiJobs: antiJobsRaw || undefined,
        oversight: isMain ? undefined : ((oversightRaw || "review") as OversightLevel),
        proofRequirements: proofRaw || undefined,
        model: isMain
          ? undefined
          : isEditing
            ? modelValue
            : modelValue || undefined,
        modelTier: modelTierRaw || undefined,
        temperament: !isEditing && temperamentRaw ? temperamentRaw : undefined,
        create: !isEditing,
      });
    },
    onSuccess: async (saved) => {
      await client.invalidateQueries({ queryKey: agentKeys.all });
      if (isMain) {
        await client.invalidateQueries({ queryKey: agentKeys.main });
      }
      onClose();
      if (!isEditing) {
        navigate(`/chat/${encodeURIComponent(saved.id)}`);
      }
    },
  });
  return (
    <Modal
      title={isEditing ? `Edit ${agent?.name}` : "New bot"}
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
            {mutation.isPending
              ? isEditing
                ? "Saving…"
                : "Creating…"
              : isEditing
                ? "Save changes"
                : "Create bot"}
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
          if (!isEditing) {
            const name = String(form.get("name") ?? "").trim();
            if (!name) {
              setNameError("Bot name is required.");
              const nameInput = event.currentTarget.elements.namedItem("name");
              if (nameInput instanceof HTMLInputElement) nameInput.focus();
              return;
            }
          }
          setNameError(null);
          mutation.mutate(form);
        }}
      >
        <FieldGroup spacing="comfortable">
          {!isEditing ? (
            <Field>
              <FieldLabel htmlFor="agent-name">Bot name</FieldLabel>
              <Input
                id="agent-name"
                name="name"
                required
                placeholder="Projects Manager"
                autoFocus
                aria-invalid={nameError ? true : undefined}
                aria-describedby={
                  nameError
                    ? "agent-name-help agent-name-error"
                    : "agent-name-help"
                }
                onChange={(event) => {
                  if (event.currentTarget.value.trim()) {
                    setNameError(null);
                  }
                }}
              />
              <FieldDescription id="agent-name-help">
                Any name works; RushDino generates a stable ID automatically.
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
          ) : (
            <Field>
              <FieldLabel htmlFor="agent-display-name">Bot name</FieldLabel>
              <Input
                id="agent-display-name"
                name="displayName"
                defaultValue={agent?.name ?? ""}
                autoFocus
              />
            </Field>
          )}
          <Field>
            <FieldLabel htmlFor="agent-description">
              Description (optional)
            </FieldLabel>
            <Input
              id="agent-description"
              name="description"
              placeholder="Short summary of what this bot helps with"
              defaultValue={agent?.description ?? ""}
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="agent-rules">
              Rules &amp; permissions (optional)
            </FieldLabel>
            <Textarea
              id="agent-rules"
              name="rules"
              rows={3}
              placeholder="Declare rules, delegation agreements, and boundaries for this bot"
              defaultValue={agent?.rules ?? ""}
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="agent-instructions">
              Instructions (optional)
            </FieldLabel>
            <Textarea
              id="agent-instructions"
              name="systemPrompt"
              rows={3}
              placeholder="Leave blank to generate default instructions from the bot name and role"
              defaultValue={agent?.systemPrompt ?? ""}
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="agent-owns">Owns</FieldLabel>
            <Input
              id="agent-owns"
              name="owns"
              placeholder="Scoped deliverables and definition of done"
              defaultValue={agent?.owns ?? ""}
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="agent-anti-jobs">Anti-jobs</FieldLabel>
            <Input
              id="agent-anti-jobs"
              name="antiJobs"
              placeholder="Actions prohibited without explicit approval"
              defaultValue={agent?.antiJobs ?? ""}
            />
          </Field>
          <div className={isMain ? "grid gap-3" : "grid gap-3 sm:grid-cols-2"}>
            {!isMain ? (
              <Field>
                <FieldLabel htmlFor="agent-oversight">Oversight</FieldLabel>
                <select
                  id="agent-oversight"
                  name="oversight"
                  className={selectClassName}
                  defaultValue={agent?.oversight ?? "review"}
                >
                  <option value="hand_over">Hand over (autonomous)</option>
                  <option value="review">Review (default)</option>
                  <option value="approve">Approve (strict confirmation)</option>
                </select>
              </Field>
            ) : null}
            <Field>
              <FieldLabel htmlFor="agent-model-tier">Model tier</FieldLabel>
              <select
                id="agent-model-tier"
                name="modelTier"
                className={selectClassName}
                defaultValue={agent?.modelTier ?? ""}
              >
                <option value="">Default (gpt-6.2-sol)</option>
                <option value="fast">Fast</option>
                <option value="balanced">Balanced</option>
                <option value="deep">Deep</option>
              </select>
            </Field>
          </div>
          {!isMain ? (
            <Field>
              <FieldLabel htmlFor="agent-model">Model (optional)</FieldLabel>
              <Input
                id="agent-model"
                name="model"
                placeholder="gpt-6.2-sol"
                defaultValue={isEditing ? (agent?.model ?? "") : "gpt-6.2-sol"}
              />
            </Field>
          ) : null}
          <Field>
            <FieldLabel htmlFor="agent-proof">Proof requirements</FieldLabel>
            <Input
              id="agent-proof"
              name="proofRequirements"
              placeholder="Required verification before reporting done"
              defaultValue={agent?.proofRequirements ?? ""}
            />
          </Field>
          {!isEditing ? (
            <Field>
              <FieldLabel htmlFor="agent-temperament">
                Temperament (optional)
              </FieldLabel>
              <Input
                id="agent-temperament"
                name="temperament"
                placeholder="curious, diligent"
              />
            </Field>
          ) : null}
        </FieldGroup>
        <ErrorNotice error={mutation.error} />
      </form>
    </Modal>
  );
}
