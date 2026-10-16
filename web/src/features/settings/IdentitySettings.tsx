import { useId, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { QuietIcon } from "@/components/QuietIcon";
import { Button } from "@/components/ui/button";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Textarea } from "@/components/ui/textarea";
import { AsyncContent, ErrorNotice } from "../../components/AsyncContent";
import { Modal } from "../../components/Modal";
import { request } from "../../lib/http";

type CoreFile = { name: string; content: string; exists: boolean };
type SoulMemoryResponse = { soul: CoreFile; identityFiles: CoreFile[] };

const identityQueryKey = ["system", "soul-memory"] as const;
const identityFiles = [
  { label: "Soul", file: "SOUL.md" },
  { label: "Identity", file: "IDENTITY.md" },
  { label: "Instructions", file: "AGENTS.md" },
  { label: "About you", file: "USER.md" },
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
    mutationFn: () =>
      request("/api/system/soul-memory/file", {
        method: "PATCH",
        body: { filename: file.name, content },
      }),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: identityQueryKey });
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
            type="button"
            variant="outline"
            onClick={onClose}
            disabled={save.isPending}
          >
            Cancel
          </Button>
          <Button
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
    queryKey: identityQueryKey,
    queryFn: ({ signal }) =>
      request<SoulMemoryResponse>("/api/system/soul-memory", { signal }),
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
        <div className="grid grid-cols-2 gap-2 p-3">
          {identityFiles.map((item) => {
            const file = files.find((entry) => entry.name === item.file);
            const available = !!file;
            return (
              <Button
                key={item.file}
                type="button"
                variant="outline"
                className="h-11 min-w-0 justify-between gap-2 bg-muted/20 px-2.5 text-xs"
                aria-label={`Edit ${item.label}`}
                title={`Edit ${item.label}`}
                disabled={!available}
                onClick={() => {
                  if (available && file) setEditing(file);
                }}
              >
                <span>{item.label}</span>
                <QuietIcon
                  name="pen"
                  size={14}
                  className="size-3.5 text-muted-foreground"
                />
              </Button>
            );
          })}
        </div>
      </AsyncContent>
      {editing ? (
        <IdentityEditor file={editing} onClose={() => setEditing(null)} />
      ) : null}
    </>
  );
}
