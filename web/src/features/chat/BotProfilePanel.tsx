import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "react-router-dom";
import { AlertCircle } from "lucide-react";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { Textarea } from "@/components/ui/textarea";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { ErrorNotice } from "@/components/AsyncContent";
import { QuietIcon } from "@/components/QuietIcon";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import { AgentEditor } from "@/features/agents/AgentEditor";
import { AgentLoopsPanel } from "@/features/agents/AgentLoopsPanel";
import { AgentMoodBadge } from "@/features/agents/AgentMoodBadge";
import { teamActivityApi } from "@/features/team-activity/api";
import { BotModelSettings } from "./BotModelSettings";
import {
  agentKeys,
  agentRoleTags,
  agentsApi,
  oversightLabel,
  type Agent,
} from "@/features/agents/api";
import "./DinoStatusCard.css";
import "./runtime-panel.css";

function parseTools(tools: string | null | undefined): string[] {
  return (
    tools
      ?.split(",")
      .map((item) => item.trim())
      .filter(Boolean) ?? []
  );
}

function BotMemoryEditor({ agent }: { agent: Agent }) {
  const client = useQueryClient();
  const [draft, setDraft] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const botMemory = useQuery({
    queryKey: agentKeys.memory(agent.id),
    queryFn: ({ signal }) => agentsApi.getMemory(agent.id, signal),
    enabled: agent.id !== "main",
  });
  const saveMemoryMutation = useMutation({
    mutationFn: (content: string) => agentsApi.saveMemory(agent.id, content),
    onSuccess: (result) => {
      client.setQueryData(agentKeys.memory(result.agentId), result);
      setDraft(null);
      setSaved(true);
    },
  });

  const value = draft ?? botMemory.data?.content ?? "";
  const dirty = draft !== null && draft !== (botMemory.data?.content ?? "");

  return (
    <div className="bot-panel-meta">
      <div className="flex items-center justify-between gap-2">
        <span className="bot-panel-label">Scoped MEMORY.md</span>
        {botMemory.data?.path ? (
          <span className="truncate text-xs text-muted-foreground">
            agents/{agent.id}/MEMORY.md
          </span>
        ) : null}
      </div>
      <p className="text-xs text-muted-foreground">
        Private to {agent.name}&apos;s seat and excluded from install-wide recall
        search.
      </p>
      <ErrorNotice error={botMemory.error ?? saveMemoryMutation.error} />
      {botMemory.isPending ? (
        <p className="text-xs text-muted-foreground">Loading memory…</p>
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
            {saved ? (
              <Badge variant="secondary" role="status">
                Saved
              </Badge>
            ) : null}
          </div>
        </div>
      )}
    </div>
  );
}

export function BotProfilePanel({
  agent,
  agentsLoading = false,
  open,
  isMobile,
  onClose,
}: {
  agent?: Agent;
  agentsLoading?: boolean;
  open: boolean;
  isMobile: boolean;
  onClose: () => void;
}) {
  const [tab, setTab] = useState<
    "contract" | "memory" | "activity" | "routines"
  >("contract");
  const [editingAgentId, setEditingAgentId] = useState<string | null>(null);
  const [confirmDeleteAgentId, setConfirmDeleteAgentId] = useState<string | null>(
    null,
  );
  const client = useQueryClient();
  const navigate = useNavigate();
  const recentActivity = useQuery({
    queryKey: ["team-activity", "profile", agent?.id ?? ""],
    queryFn: ({ signal }) =>
      teamActivityApi.list(agent!.id, "", null, null, signal, { limit: 20 }),
    enabled: Boolean(agent?.id && tab === "activity"),
    refetchInterval: tab === "activity" ? 5000 : false,
  });
  const editing = Boolean(agent && editingAgentId === agent.id);
  const confirmDelete = Boolean(agent && confirmDeleteAgentId === agent.id);
  const resumeMutation = useMutation({
    mutationFn: (id: string) => agentsApi.resume(id),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: agentKeys.all });
    },
  });
  const deleteMutation = useMutation({
    mutationFn: (id: string) => agentsApi.delete(id),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: agentKeys.all });
      setConfirmDeleteAgentId(null);
      navigate("/chat");
    },
  });

  if (!agentsLoading && !agent) return null;

  const tags = agent ? agentRoleTags(agent) : [];
  const tools = agent ? parseTools(agent.tools) : [];

  const body = agent ? (
    <ScrollArea
      className="min-h-0 flex-1 overflow-hidden"
      viewportProps={{ "aria-label": `${agent.name} details` }}
    >
      <section className="dino-card" aria-label={`${agent.name} profile`}>
        <div className="dino-card-head">
          <AgentAvatar
            id={agent.id}
            name={agent.name}
            avatar={agent.avatar}
            mood={agent.mood}
            pendingApprovalCount={agent.pendingApprovalCount}
            lastCompletedAt={agent.lastCompletedAt}
            size={56}
          />
          <div className="flex min-w-0 flex-col items-center gap-1.5">
            <h2>{agent.name}</h2>
            <div className="flex flex-wrap items-center justify-center gap-1.5">
              <AgentMoodBadge mood={agent.mood} title={agent.activeTask} />
              {agent.spaceOwner ? (
                <Badge variant="outline">Space: {agent.spaceOwner}</Badge>
              ) : null}
            </div>
          </div>
        </div>
        {agent.activeTask ? (
          <p className="text-center text-xs text-muted-foreground">
            {agent.activeTask}
          </p>
        ) : null}
      </section>

      <div className="mb-2.5">
        <BotModelSettings bot={agent} disabled={Boolean(agent.spaceOwner)} />
      </div>

      <div className="mb-2.5 flex justify-center">
        <ToggleGroup
          variant="segmented"
          size="sm"
          value={[tab]}
          aria-label="Bot panel view"
          onValueChange={(values) => {
            const next = values[0];
            if (
              next === "contract" ||
              next === "memory" ||
              next === "activity" ||
              next === "routines"
            ) {
              setTab(next);
            }
          }}
        >
          <ToggleGroupItem value="contract">Contract</ToggleGroupItem>
          <ToggleGroupItem value="memory">Memory</ToggleGroupItem>
          <ToggleGroupItem value="activity">Activity</ToggleGroupItem>
          <ToggleGroupItem value="routines">Routines</ToggleGroupItem>
        </ToggleGroup>
      </div>

      {tab === "contract" ? (
        <div className="bot-panel-meta">
          {agent.pausedReason ? (
            <Alert variant="default" appearance="boxed">
              <AlertCircle />
              <AlertDescription>
                <div className="flex flex-col gap-2">
                  <span>Paused: {agent.pausedReason}</span>
                  <ErrorNotice error={resumeMutation.error} />
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={resumeMutation.isPending}
                    onClick={() => resumeMutation.mutate(agent.id)}
                  >
                    {resumeMutation.isPending ? "Resuming…" : "Resume bot"}
                  </Button>
                </div>
              </AlertDescription>
            </Alert>
          ) : null}

          {agent.rules ? (
            <div className="bot-panel-row">
              <span className="bot-panel-label">Rules</span>
              <p className="bot-panel-value whitespace-pre-wrap">
                {agent.rules}
              </p>
            </div>
          ) : null}
          <div className="bot-panel-row">
            <span className="bot-panel-label">Role</span>
            <p className="bot-panel-value">
              {agent.description || "Autonomous peer bot"}
            </p>
          </div>
          <div className="bot-panel-row">
            <span className="bot-panel-label">Owns</span>
            <p className="bot-panel-value">{agent.owns || "Not specified"}</p>
          </div>
          <div className="bot-panel-row">
            <span className="bot-panel-label">Won&apos;t do</span>
            <p className="bot-panel-value">
              {agent.antiJobs || "Not specified"}
            </p>
          </div>
          <div className="bot-panel-row">
            <span className="bot-panel-label">Oversight &amp; proof</span>
            <p className="bot-panel-value">
              {oversightLabel(agent.oversight)}
              {agent.proofRequirements
                ? ` · ${agent.proofRequirements}`
                : ""}
            </p>
          </div>
          {(tools.length > 0 || tags.length > 0) && (
            <div className="bot-panel-row">
              <span className="bot-panel-label">Tools &amp; tags</span>
              <div className="mt-1 flex flex-wrap gap-1">
                {tools.map((tool) => (
                  <Badge key={`tool-${tool}`} variant="secondary">
                    {tool}
                  </Badge>
                ))}
                {tags.map((tag) => (
                  <Badge key={`tag-${tag}`} variant="outline">
                    {tag}
                  </Badge>
                ))}
              </div>
            </div>
          )}

          {!agent.spaceOwner ? (
            <>
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  onClick={() => setEditingAgentId(agent.id)}
                >
                  Edit bot
                </Button>
                {!confirmDelete ? (
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    onClick={() => setConfirmDeleteAgentId(agent.id)}
                  >
                    Delete bot
                  </Button>
                ) : (
                  <>
                    <Button
                      type="button"
                      variant="destructive"
                      size="sm"
                      disabled={deleteMutation.isPending}
                      onClick={() => deleteMutation.mutate(agent.id)}
                    >
                      {deleteMutation.isPending ? "Deleting…" : "Confirm delete"}
                    </Button>
                    <Button
                      type="button"
                      variant="ghost"
                      size="sm"
                      disabled={deleteMutation.isPending}
                      onClick={() => setConfirmDeleteAgentId(null)}
                    >
                      Cancel
                    </Button>
                  </>
                )}
              </div>
              <ErrorNotice error={deleteMutation.error} />
            </>
          ) : (
            <p className="text-xs text-muted-foreground">
              Managed by the {agent.spaceOwner} Space.
            </p>
          )}
        </div>
      ) : tab === "memory" ? (
        <BotMemoryEditor key={agent.id} agent={agent} />
      ) : tab === "activity" ? (
        <div className="bot-panel-meta">
          <div className="flex items-center justify-between">
            <span className="bot-panel-label">Recent activity</span>
            <Link
              to={`/team-activity?agent=${encodeURIComponent(agent.id)}`}
              className="text-xs underline text-muted-foreground hover:text-foreground"
            >
              Open daily log
            </Link>
          </div>
          <ErrorNotice error={recentActivity.error} />
          {recentActivity.isPending ? (
            <p className="text-xs text-muted-foreground">Loading activity…</p>
          ) : (recentActivity.data?.items ?? []).length === 0 ? (
            <p className="text-xs text-muted-foreground">
              No activity recorded for {agent.name} yet.
            </p>
          ) : (
            <div className="flex flex-col gap-2">
              {(recentActivity.data?.items ?? []).map((item) => (
                <div
                  key={item.id}
                  className="rounded-md border border-border/70 p-2 text-xs"
                >
                  <div className="flex items-center justify-between gap-2 text-muted-foreground">
                    <span className="truncate font-medium text-foreground">
                      {item.from_agent} → {item.to_agent}
                    </span>
                    <Badge variant="outline">{item.kind ?? item.state}</Badge>
                  </div>
                  <p className="mt-1 line-clamp-3 text-muted-foreground">
                    {item.content}
                  </p>
                </div>
              ))}
            </div>
          )}
        </div>
      ) : (
        <div className="bot-panel-row">
          <AgentLoopsPanel agentId={agent.id} agents={[agent]} />
        </div>
      )}
    </ScrollArea>
  ) : (
    <div className="p-3 text-xs text-muted-foreground">
      Loading bot details…
    </div>
  );

  const editorModal =
    editing && agent ? (
      <AgentEditor agent={agent} onClose={() => setEditingAgentId(null)} />
    ) : null;

  if (isMobile) {
    return (
      <>
        <Sheet
          open={open}
          onOpenChange={(value) => {
            if (!value) onClose();
          }}
        >
          <SheetContent
            id="chat-runtime-status"
            showCloseButton={false}
            size="sm"
          >
            <div className="flex h-full min-h-0 flex-col gap-2">
              <div className="flex items-center justify-between">
                <SheetTitle>{agent?.name ?? "Bot details"}</SheetTitle>
                <Button
                  variant="ghost"
                  size="icon-xs"
                  aria-label="Close bot details"
                  onClick={onClose}
                >
                  <QuietIcon name="close" />
                </Button>
              </div>
              {body}
            </div>
          </SheetContent>
        </Sheet>
        {editorModal}
      </>
    );
  }

  if (!open) return editorModal;
  return (
    <>
      <aside
        id="chat-runtime-status"
        aria-label="Bot details"
        className="runtime-status"
      >
        {body}
      </aside>
      {editorModal}
    </>
  );
}
