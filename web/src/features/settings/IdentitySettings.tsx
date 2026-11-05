import { useId, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Textarea } from "@/components/ui/textarea";
import { AsyncContent, ErrorNotice } from "../../components/AsyncContent";
import { Modal } from "../../components/Modal";
import {
  brainKeys,
  soulMemoryApi,
  type MemoryFile as CoreFile,
} from "../brain/api";

const identityFiles = [
  {
    label: "Soul",
    file: "SOUL.md",
    description: "Personality, values and tone.",
  },
  {
    label: "Identity",
    file: "IDENTITY.md",
    description: "Name, role and how Dino introduces itself.",
  },
  {
    label: "Instructions",
    file: "AGENTS.md",
    description: "Working rules for your agents.",
  },
  {
    label: "About you",
    file: "USER.md",
    description: "Your preferences and personal context.",
  },
];

function IdentityEditor({
  file,
  onClose,
}: {
  file: CoreFile;
  onClose: () => void;
}) {
  const formId = useId();
  const contentId = useId();
  const [content, setContent] = useState(file.content);
  const client = useQueryClient();
  const save = useMutation({
    mutationFn: () => soulMemoryApi.saveCoreFile(file.name, content),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: brainKeys.soulMemory });
      onClose();
    },
  });
  const label =
    identityFiles.find((item) => item.file === file.name)?.label ??
    "Instructions";

  return (
    <Modal
      title={label}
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
            disabled={save.isPending || content === file.content}
          >
            {save.isPending ? "Saving…" : "Save file"}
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
            <FieldLabel htmlFor={contentId}>{label} contents</FieldLabel>
            <Textarea
              id={contentId}
              name="content"
              rows={16}
              value={content}
              onChange={(event) => setContent(event.target.value)}
              disabled={save.isPending}
              autoFocus
            />
          </Field>
        </FieldGroup>
        <ErrorNotice error={save.error} />
      </form>
    </Modal>
  );
}

export function IdentitySettings() {
  const [editing, setEditing] = useState<CoreFile | null>(null);
  const identity = useQuery({
    queryKey: brainKeys.soulMemory,
    queryFn: ({ signal }) => soulMemoryApi.state(signal),
    staleTime: 60000,
  });
  const files = identity.data
    ? [identity.data.soul, ...identity.data.identityFiles]
    : [];

  return (
    <>
      <AsyncContent
        pending={identity.isPending}
        error={identity.error}
        retry={identity.refetch}
      >
        {identityFiles.map((item) => {
          const file = files.find((entry) => entry.name === item.file);
          return (
            <div key={item.file} className="settings-row">
              <div className="settings-row-content">
                <p className="settings-row-name">{item.label}</p>
                <p className="settings-row-description">{item.description}</p>
              </div>
              <Button
                type="button"
                variant="ghost"
                size="lg"
                aria-label={`Edit ${item.label}`}
                disabled={!file}
                onClick={() => {
                  if (file) setEditing(file);
                }}
              >
                Edit
              </Button>
            </div>
          );
        })}
      </AsyncContent>
      {editing ? (
        <IdentityEditor file={editing} onClose={() => setEditing(null)} />
      ) : null}
    </>
  );
}
