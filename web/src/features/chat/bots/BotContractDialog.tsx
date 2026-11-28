import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import { ErrorNotice } from "@/components/AsyncContent";
import { Modal } from "@/components/Modal";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { AgentEditor } from "@/features/agents/AgentEditor";
import { agentKeys, agentsApi, type Agent } from "@/features/agents/api";
import { attentionKeys } from "@/lib/attentionApi";
import { PanelField } from "../inspector/PanelSection";

function BotMemoryEditor({ agent }: { agent: Agent }) {
  const client = useQueryClient();
  const [draft, setDraft] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const botMemory = useQuery({
    queryKey: agentKeys.memory(agent.id),
    queryFn: ({ signal }) => agentsApi.getMemory(agent.id, signal),
  });
  const saveMemoryMutation = useMutation({
    mutationFn: (content: string) => agentsApi.saveMemory(agent.id, content),
    onSuccess: (result) => {
      client.setQueryData(agentKeys.memory(result.agentId), result);
      setDraft(null);
      setSaved(true);
    },
  });
  const undoMemoryMutation = useMutation({
    mutationFn: () => agentsApi.undoMemory(agent.id),
    onSuccess: (result) => {
      client.setQueryData(agentKeys.memory(result.agentId), result);
      setDraft(null);
      setSaved(false);
    },
  });
  const newest = botMemory.data?.versions?.[0];

  const value = draft ?? botMemory.data?.content ?? "";
  const dirty = draft !== null && draft !== (botMemory.data?.content ?? "");

  return (
    <section className="flex flex-col gap-1.5" aria-label="Memory">
      <div className="flex items-center justify-between gap-2 px-0.5">
        <h3 className="text-sm font-normal text-subtle-foreground">Memory</h3>
        {newest ? (
          <span className="truncate">Version {newest.version}</span>
        ) : null}
      </div>
      <p className="p-2 text-sm text-muted-foreground">
        Private to {agent.name}&apos;s seat and excluded from install-wide
        recall search.
      </p>
      <ErrorNotice
        error={
          botMemory.error ?? saveMemoryMutation.error ?? undoMemoryMutation.error
        }
      />
      {botMemory.isPending ? (
        <p className="p-2 text-sm text-muted-foreground">Loading memory…</p>
      ) : (
        <div className="flex flex-col gap-2">
          <Textarea
            aria-label={`${agent.name} scoped memory`}
            rows={10}
            value={value}
            onChange={(event) => {
              setDraft(event.target.value);
              setSaved(false);
            }}
            placeholder={`Notes, conventions, and standing context for ${agent.name}…`}
          />
          <div className="flex items-center gap-2">
            <Button
              type="button"
              size="sm"
              disabled={saveMemoryMutation.isPending || !dirty}
              onClick={() => saveMemoryMutation.mutate(value)}
            >
              {saveMemoryMutation.isPending ? "Saving…" : "Save memory"}
            </Button>
            {newest ? (
              <Button
                type="button"
                size="sm"
                variant="secondary"
                disabled={undoMemoryMutation.isPending}
                onClick={() => undoMemoryMutation.mutate()}
              >
                Undo
              </Button>
            ) : null}
            {saved ? (
              <Badge variant="secondary" role="status">
                Saved
              </Badge>
            ) : null}
          </div>
        </div>
      )}
    </section>
  );
}

export function BotContractDialog({
  agent,
  onClose,
}: {
  agent: Agent;
  onClose: () => void;
}) {
  const [editing, setEditing] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const client = useQueryClient();
  const navigate = useNavigate();
  const isDino = agent.id === "main";
  const deleteMutation = useMutation({
    mutationFn: () => agentsApi.delete(agent.id),
    onSuccess: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: agentKeys.all }),
        client.invalidateQueries({ queryKey: attentionKeys.all }),
      ]);
      onClose();
      navigate("/chat");
    },
  });

  if (isDino) return <AgentEditor agent={agent} onClose={onClose} />;

  return (
    <Modal
      title={`${agent.name} contract`}
      onClose={onClose}
      busy={deleteMutation.isPending}
    >
      <div className="flex flex-col gap-4">
        <dl className="flex flex-col rounded-xl border border-border bg-card p-1">
          <PanelField label="Rules">
            <span className="whitespace-pre-wrap">
              {agent.rules || "Not specified"}
            </span>
          </PanelField>
          <PanelField label="Owns">{agent.owns || "Not specified"}</PanelField>
          <PanelField label="Won’t do">
            {agent.antiJobs || "Not specified"}
          </PanelField>
          <PanelField label="Proof">
            {agent.proofRequirements || "Not specified"}
          </PanelField>
        </dl>
        {agent.spaceOwner ? (
          <p className="text-sm text-muted-foreground">
            Managed by the {agent.spaceOwner} Space.
          </p>
        ) : (
          <div className="flex flex-wrap items-center gap-2">
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => setEditing(true)}
            >
              Edit bot
            </Button>
            {confirmDelete ? (
              <>
                <Button
                  type="button"
                  variant="destructive"
                  size="sm"
                  disabled={deleteMutation.isPending}
                  onClick={() => deleteMutation.mutate()}
                >
                  {deleteMutation.isPending ? "Deleting…" : "Confirm delete"}
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  disabled={deleteMutation.isPending}
                  onClick={() => setConfirmDelete(false)}
                >
                  Cancel
                </Button>
              </>
            ) : (
              <Button
                type="button"
                variant="ghost"
                size="sm"
                onClick={() => setConfirmDelete(true)}
              >
                Delete bot
              </Button>
            )}
            <ErrorNotice error={deleteMutation.error} />
          </div>
        )}
        <BotMemoryEditor agent={agent} />
      </div>
      {editing && (
        <AgentEditor agent={agent} onClose={() => setEditing(false)} />
      )}
    </Modal>
  );
}
