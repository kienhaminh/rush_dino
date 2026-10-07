import { useIsMobile } from "@/hooks/use-mobile";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { Badge } from "@/components/ui/badge";
import { Field, FieldLabel, FieldGroup } from "@/components/ui/field";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { Progress } from "@/components/ui/progress";
import { Separator } from "@/components/ui/separator";
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { QuietIcon } from "@/components/QuietIcon";
import { request } from "../../lib/http";
import { Modal } from "../../components/Modal";
import { AsyncContent, ErrorNotice } from "../../components/AsyncContent";
import type { ProviderProfile } from "../settings/api";

type LimitsToday = {
  spentUsd: number;
  caps: { scope: string; capUsd: number | null }[];
};
type CoreFile = { name: string; content: string; exists: boolean };
type SoulMemoryResponse = { soul: CoreFile; identityFiles: CoreFile[] };
const identityKey = ["system", "soul-memory"];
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
  const [content, setContent] = useState(file.content);
  const client = useQueryClient();
  const save = useMutation({
    mutationFn: () =>
      request("/api/system/soul-memory/file", {
        method: "PATCH",
        body: { filename: file.name, content },
      }),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: identityKey });
      onClose();
    },
  });
  return (
    <Modal title={file.name} busy={save.isPending} onClose={onClose}>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          save.mutate();
        }}
      >
        <FieldGroup>
          <Field>
            <FieldLabel htmlFor="identity-content">Instructions</FieldLabel>
            <Textarea
              id="identity-content"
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
        <div className="mt-4 flex justify-end gap-2">
          <Button type="button" onClick={onClose} disabled={save.isPending}>
            Cancel
          </Button>
          <Button
            type="submit"
            disabled={save.isPending || content === file.content}
          >
            {save.isPending ? "Saving…" : "Save file"}
          </Button>
        </div>
      </form>
    </Modal>
  );
}

export function ChatInspector({
  open,
  activeProfile,
  activeModel,
  onOpenModelPicker,
  onClose,
}: {
  open: boolean;
  activeProfile?: ProviderProfile;
  activeModel: string;
  onOpenModelPicker: () => void;
  onClose: () => void;
}) {
  const isMobile = useIsMobile(1024);
  const [editing, setEditing] = useState<CoreFile | null>(null);
  const limits = useQuery({
    queryKey: ["limits", "today"],
    queryFn: ({ signal }) =>
      request<LimitsToday>("/api/limits/today", { signal }),
    refetchInterval: 30000,
  });
  const identity = useQuery({
    queryKey: identityKey,
    queryFn: ({ signal }) =>
      request<SoulMemoryResponse>("/api/system/soul-memory", { signal }),
    staleTime: 60000,
  });
  const capabilities = useQuery({
    queryKey: ["system", "capabilities"],
    queryFn: async ({ signal }) => {
      const [tools, skills] = await Promise.all([
        request<{ tools: { name: string }[] }>("/api/system/tools", { signal }),
        request<{ items: { name: string; description: string }[] }>(
          "/api/skills",
          { signal },
        ),
      ]);
      return { tools: tools.tools, skills: skills.items };
    },
    staleTime: 60000,
  });
  const cap = limits.data?.caps.find((item) => item.scope === "global")?.capUsd;
  const files = identity.data
    ? [identity.data.soul, ...identity.data.identityFiles]
    : [];
  const content = (
    <>
      {" "}
      <header className="dino-inspector-header">
        {isMobile ? (
          <SheetTitle className="text-sm font-semibold">
            Dino settings
          </SheetTitle>
        ) : (
          <h2 className="text-sm font-semibold">Dino settings</h2>
        )}
        {isMobile && (
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label="Close Dino settings"
            onClick={onClose}
          >
            <QuietIcon name="close" size={15} />
          </Button>
        )}
      </header>
      <div className="dino-inspector-body flex min-h-0 flex-1 flex-col overflow-y-auto">
        <section className="flex flex-col gap-2">
          <div className="text-sm text-muted-foreground">Model</div>
          <div className="flex items-center justify-between gap-2">
            <b>
              {activeModel ||
                activeProfile?.default_model ||
                "Provider default"}
            </b>
            <Button variant="ghost" size="sm" onClick={onOpenModelPicker}>
              Change
            </Button>
          </div>
          <div className="text-sm text-muted-foreground">
            {activeProfile
              ? `${activeProfile.name} · ${activeProfile.auth_method === "oauth" ? "OAuth" : activeProfile.provider_kind === "ollama" ? "Local" : "API key"}`
              : "Automatic provider"}
          </div>
        </section>
        <Separator />
        <section className="flex flex-col gap-2">
          <div className="text-sm text-muted-foreground">Identity</div>
          <AsyncContent
            pending={identity.isPending}
            error={identity.error}
            retry={identity.refetch}
          >
            {identityFiles.map((item) => {
              const file = files.find((entry) => entry.name === item.file);
              const preview = file?.content
                .split("\n")
                .map((line) => line.replace(/^#+\s*/, "").trim())
                .find(Boolean);
              return (
                <div key={item.file} className="flex flex-col gap-1">
                  <div className="flex items-center justify-between gap-2">
                    <b>{item.label}</b>
                    <span className="flex items-center gap-2">
                      <span className="text-xs text-muted-foreground">
                        {item.file}
                      </span>
                      <Button
                        variant="ghost"
                        size="icon-xs"
                        aria-label={`Edit ${item.file}`}
                        title={`Edit ${item.file}`}
                        disabled={!file}
                        onClick={() => file && setEditing(file)}
                      >
                        <QuietIcon name="pen" size={12} />
                      </Button>
                    </span>
                  </div>
                  <div className="text-sm text-muted-foreground">
                    {preview ||
                      (file?.exists ? "Empty file" : "Not created yet")}
                  </div>
                </div>
              );
            })}
          </AsyncContent>
        </section>
        <Separator />
        <section className="flex flex-col gap-2">
          <div className="text-sm text-muted-foreground">Capabilities</div>
          <AsyncContent
            pending={capabilities.isPending}
            error={capabilities.error}
            retry={capabilities.refetch}
          >
            {capabilities.data && (
              <>
                <div className="flex items-center justify-between gap-2">
                  <b>
                    {capabilities.data.tools.length} tools ·{" "}
                    {capabilities.data.skills.length} skills
                  </b>
                </div>
                <div className="flex flex-wrap gap-1">
                  {capabilities.data.skills.map((skill) => (
                    <Badge
                      variant="secondary"
                      key={skill.name}
                      title={skill.description}
                    >
                      {skill.name}
                    </Badge>
                  ))}
                </div>
                {capabilities.data.skills.length === 0 && (
                  <div className="text-sm text-muted-foreground">
                    No skills installed
                  </div>
                )}
              </>
            )}
          </AsyncContent>
        </section>
        <Separator />
        <section className="flex flex-col gap-2">
          <div className="text-sm text-muted-foreground">Spend today</div>
          <AsyncContent
            pending={limits.isPending}
            error={limits.error}
            retry={limits.refetch}
          >
            {limits.data && (
              <>
                <div className="flex items-center justify-between gap-2">
                  <b>
                    ${limits.data.spentUsd.toFixed(2)}
                    {cap != null ? ` / $${cap.toFixed(2)}` : ""}
                  </b>
                </div>
                {cap != null && (
                  <Progress
                    aria-label="Daily spending"
                    value={
                      cap > 0
                        ? Math.min((limits.data.spentUsd / cap) * 100, 100)
                        : 100
                    }
                  />
                )}
                <div className="text-sm text-muted-foreground">
                  {cap == null
                    ? "No daily cap"
                    : cap === 0
                      ? "API-key calls paused"
                      : "Daily cap"}{" "}
                  · API-key calls only
                </div>
              </>
            )}
          </AsyncContent>
        </section>
        <Separator />
      </div>
      {editing && (
        <IdentityEditor file={editing} onClose={() => setEditing(null)} />
      )}
    </>
  );
  if (!isMobile)
    return (
      <aside
        aria-label="Dino settings"
        aria-hidden={!open}
        inert={!open}
        data-open={open}
        className="dino-inspector"
      >
        <div className="dino-inspector-content">{content}</div>
      </aside>
    );
  return (
    <Sheet
      open={open}
      onOpenChange={(value) => {
        if (!value) onClose();
      }}
    >
      <SheetContent
        showCloseButton={false}
        className="flex w-[300px] flex-col gap-0 p-0"
      >
        {content}
      </SheetContent>
    </Sheet>
  );
}
