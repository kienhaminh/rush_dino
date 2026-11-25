import { useId, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { AsyncContent, ErrorNotice } from "../../components/AsyncContent";
import { Modal } from "../../components/Modal";
import { agentKeys, agentsApi, type Agent } from "../agents/api";

function PrimaryBotEditor({
  bot,
  onClose,
}: {
  bot: Agent;
  onClose: () => void;
}) {
  const formId = useId();
  const displayNameId = useId();
  const descriptionId = useId();
  const promptId = useId();
  const rulesId = useId();

  const [displayName, setDisplayName] = useState(bot.name);
  const [description, setDescription] = useState(bot.description);
  const [systemPrompt, setSystemPrompt] = useState(bot.systemPrompt ?? "");
  const [rules, setRules] = useState(bot.rules ?? "");

  const client = useQueryClient();
  const save = useMutation({
    mutationFn: () =>
      agentsApi.persist({
        name: "main",
        displayName,
        description,
        systemPrompt,
        rules,
        create: false,
      }),
    onSuccess: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: agentKeys.main }),
        client.invalidateQueries({ queryKey: agentKeys.all }),
      ]);
      onClose();
    },
  });

  const dirty =
    displayName !== bot.name ||
    description !== bot.description ||
    systemPrompt !== (bot.systemPrompt ?? "") ||
    rules !== (bot.rules ?? "");

  return (
    <Modal
      title="Primary Bot (Dino)"
      busy={save.isPending}
      onClose={onClose}
      footer={
        <div className="flex justify-end gap-2">
          <Button
            size="lg"
            type="button"
            variant="outline"
            onClick={onClose}
            disabled={save.isPending}
          >
            Cancel
          </Button>
          <Button
            size="lg"
            type="submit"
            form={formId}
            disabled={save.isPending || !dirty}
          >
            {save.isPending ? "Saving…" : "Save"}
          </Button>
        </div>
      }
    >
      <form
        id={formId}
        onSubmit={(event) => {
          event.preventDefault();
          save.mutate();
        }}
      >
        <FieldGroup>
          <Field>
            <FieldLabel htmlFor={displayNameId}>Display name</FieldLabel>
            <Input
              id={displayNameId}
              value={displayName}
              onChange={(event) => setDisplayName(event.target.value)}
              disabled={save.isPending}
            />
          </Field>
          <Field>
            <FieldLabel htmlFor={descriptionId}>Description</FieldLabel>
            <Input
              id={descriptionId}
              value={description}
              onChange={(event) => setDescription(event.target.value)}
              disabled={save.isPending}
            />
          </Field>
          <Field>
            <FieldLabel htmlFor={promptId}>System prompt</FieldLabel>
            <Textarea
              id={promptId}
              rows={6}
              value={systemPrompt}
              onChange={(event) => setSystemPrompt(event.target.value)}
              disabled={save.isPending}
              autoFocus
            />
          </Field>
          <Field>
            <FieldLabel htmlFor={rulesId}>Rules &amp; permissions</FieldLabel>
            <Textarea
              id={rulesId}
              rows={5}
              value={rules}
              onChange={(event) => setRules(event.target.value)}
              disabled={save.isPending}
              placeholder="One rule per line or free-form instructions for coordination and boundaries."
            />
          </Field>
        </FieldGroup>
        <ErrorNotice error={save.error} />
      </form>
    </Modal>
  );
}

export function IdentitySettings() {
  const [editing, setEditing] = useState(false);
  const mainBot = useQuery({
    queryKey: agentKeys.main,
    queryFn: ({ signal }) => agentsApi.getMain(signal),
    staleTime: 60000,
  });

  return (
    <>
      <AsyncContent
        pending={mainBot.isPending}
        error={mainBot.error}
        retry={mainBot.refetch}
      >
        {mainBot.data ? (
          <div className="settings-row">
            <div className="settings-row-content">
              <p className="settings-row-name">{mainBot.data.name}</p>
              <p className="settings-row-description">
                {mainBot.data.description || "Primary workspace bot"}
              </p>
            </div>
            <Button
              type="button"
              variant="ghost"
              size="lg"
              aria-label="Edit Primary Bot (Dino)"
              onClick={() => setEditing(true)}
            >
              Edit
            </Button>
          </div>
        ) : null}
      </AsyncContent>
      {editing && mainBot.data ? (
        <PrimaryBotEditor
          bot={mainBot.data}
          onClose={() => setEditing(false)}
        />
      ) : null}
    </>
  );
}
