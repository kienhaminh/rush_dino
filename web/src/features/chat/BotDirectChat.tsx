import { Fragment, useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Bubble, BubbleContent } from "@/components/ui/bubble";
import { Button } from "@/components/ui/button";
import {
  Empty,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from "@/components/ui/empty";
import { Composer } from "@/components/ui/composer";
import {
  Message,
  MessageContent,
  MessageFooter,
} from "@/components/ui/message";
import {
  MessageScroller,
  MessageScrollerButton,
  MessageScrollerContent,
  MessageScrollerItem,
  MessageScrollerProvider,
  MessageScrollerViewport,
} from "@/components/ui/message-scroller";
import { Input } from "@/components/ui/input";
import { Marker, MarkerContent } from "@/components/ui/marker";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { AsyncContent, ErrorNotice } from "@/components/AsyncContent";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import { agentKeys, agentsApi, type Agent } from "@/features/agents/api";
import { settingsApi, settingsKeys } from "@/features/settings/api";
import {
  teamActivityApi,
  type TeamMessage,
} from "@/features/team-activity/api";
import { request, segment } from "@/lib/http";
import type { InputRequest } from "./api";
import { MarkdownContent } from "./MarkdownContent";
import { QuestionForm } from "./QuestionForm";
import { ConversationTitle } from "./ConversationTitle";
import { TurnRow } from "./TurnView";
import "./chat-layout.css";

function formatShortTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "";
  return date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

function dayKey(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso.slice(0, 10);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

function formatDayHeading(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso.slice(0, 10);
  const now = new Date();
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const target = new Date(d.getFullYear(), d.getMonth(), d.getDate());
  const diffDays = Math.round(
    (today.getTime() - target.getTime()) / (24 * 60 * 60 * 1000),
  );
  if (diffDays === 0) return "Today";
  if (diffDays === 1) return "Yesterday";
  return d.toLocaleDateString([], {
    weekday: "short",
    month: "short",
    day: "numeric",
  });
}

function isHumanOrMain(actor: string): boolean {
  return actor === "operator" || actor === "user" || actor === "main";
}

/** Which side of the direct thread a message sits on. */
function sideOf(
  item: TeamMessage,
  agentId: string,
): "operator" | "bot" | "handoff" {
  if (item.to_agent === agentId && isHumanOrMain(item.from_agent))
    return "operator";
  if (item.from_agent === agentId && isHumanOrMain(item.to_agent)) return "bot";
  return "handoff";
}

function requestBelongsToAgent(
  req: InputRequest,
  agentId: string,
  displayName: string,
): boolean {
  const conv = req.conversationId ?? "";
  const sess = req.sessionId ?? "";
  return (
    conv === agentId ||
    conv === `inbox-${agentId}` ||
    conv.startsWith(`inbox-${agentId}@`) ||
    sess === agentId ||
    sess === `inbox-${agentId}` ||
    sess.startsWith(`inbox-${agentId}@`) ||
    req.payload.spec.title === `${displayName} needs your approval` ||
    req.payload.spec.title === `${displayName} wants to run a risky command`
  );
}

const BOT_DRAFT_KEY_PREFIX = "rushdino-bot-draft-v1:";

function readBotDraft(agentId: string): string {
  try {
    return (
      window.sessionStorage.getItem(`${BOT_DRAFT_KEY_PREFIX}${agentId}`) ?? ""
    );
  } catch {
    return "";
  }
}

function writeBotDraft(agentId: string, value: string): void {
  try {
    const key = `${BOT_DRAFT_KEY_PREFIX}${agentId}`;
    if (value) window.sessionStorage.setItem(key, value);
    else window.sessionStorage.removeItem(key);
  } catch {
    /* Ignore storage unavailability in restricted browser contexts. */
  }
}

export function BotDirectChat({
  agentId,
  agent,
  agentsLoading,
}: {
  agentId: string;
  agent?: Agent;
  agentsLoading: boolean;
}) {
  const [draft, setDraft] = useState(() => readBotDraft(agentId));
  const [olderItems, setOlderItems] = useState<TeamMessage[]>([]);
  const [olderCursor, setOlderCursor] = useState<string | null | undefined>(
    undefined,
  );
  const [loadingOlder, setLoadingOlder] = useState(false);
  const [olderError, setOlderError] = useState<unknown>(null);
  const [expandedIds, setExpandedIds] = useState<Record<string, boolean>>({});
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [handoffOpen, setHandoffOpen] = useState(false);
  const [handoffTarget, setHandoffTarget] = useState("");
  const [handoffMessage, setHandoffMessage] = useState("");

  const client = useQueryClient();

  const activityQuery = useQuery({
    queryKey: ["team-activity", "direct", agentId],
    queryFn: ({ signal }) =>
      teamActivityApi.list(agentId, "", null, null, signal, { limit: 50 }),
    refetchInterval: 3000,
    retry: 1,
  });

  const inputRequestsQuery = useQuery({
    queryKey: ["input-requests"],
    queryFn: ({ signal }) =>
      request<{ items: InputRequest[] }>("/api/input-requests", { signal }),
    enabled: Boolean(agent),
    refetchInterval: 2000,
    retry: 1,
  });

  const agentsQuery = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
    retry: false,
  });

  const profilesQuery = useQuery({
    queryKey: settingsKeys.profiles,
    queryFn: ({ signal }) => settingsApi.profiles(signal),
    retry: false,
  });

  const sendMutation = useMutation({
    mutationFn: (message: string) =>
      request(`/api/agents/${segment(agentId)}/assign`, {
        method: "POST",
        body: { message },
      }),
    onSuccess: async () => {
      setDraft("");
      writeBotDraft(agentId, "");
      await Promise.all([
        client.invalidateQueries({
          queryKey: ["team-activity", "direct", agentId],
        }),
        client.invalidateQueries({
          queryKey: ["team-activity", "sidebar-previews"],
        }),
        client.invalidateQueries({ queryKey: agentKeys.all }),
      ]);
    },
  });

  const handoffMutation = useMutation({
    mutationFn: ({ to, message }: { to: string; message: string }) =>
      request(`/api/agents/${segment(agentId)}/handoff`, {
        method: "POST",
        body: { to, message },
      }),
    onSuccess: async (_data, vars) => {
      setHandoffMessage("");
      setHandoffOpen(false);
      await Promise.all([
        client.invalidateQueries({
          queryKey: ["team-activity", "direct", agentId],
        }),
        client.invalidateQueries({
          queryKey: ["team-activity", "direct", vars.to],
        }),
        client.invalidateQueries({
          queryKey: ["team-activity", "sidebar-previews"],
        }),
        client.invalidateQueries({ queryKey: agentKeys.all }),
      ]);
    },
  });

  const messages = useMemo(() => {
    const byId = new Map<string, TeamMessage>();
    for (const item of olderItems) byId.set(item.id, item);
    for (const item of activityQuery.data?.items ?? []) byId.set(item.id, item);
    return Array.from(byId.values()).sort((a, b) =>
      a.created_at.localeCompare(b.created_at),
    );
  }, [olderItems, activityQuery.data?.items]);

  const effectiveCursor =
    olderCursor === undefined
      ? (activityQuery.data?.nextCursor ?? null)
      : olderCursor;

  const loadOlder = async () => {
    if (!effectiveCursor || loadingOlder) return;
    setLoadingOlder(true);
    setOlderError(null);
    try {
      const page = await teamActivityApi.list(
        agentId,
        "",
        effectiveCursor,
        null,
        undefined,
        { limit: 50 },
      );
      setOlderItems((prev) => [...prev, ...page.items]);
      setOlderCursor(page.nextCursor);
    } catch (err) {
      setOlderError(err);
    } finally {
      setLoadingOlder(false);
    }
  };

  const displayName = agent?.name ?? agentId;
  const pendingRequests = useMemo(
    () =>
      (inputRequestsQuery.data?.items ?? []).filter((req) =>
        requestBelongsToAgent(req, agentId, displayName),
      ),
    [inputRequestsQuery.data?.items, agentId, displayName],
  );

  const otherPeers = useMemo(
    () =>
      (agentsQuery.data?.items ?? []).filter(
        (candidate) => candidate.id !== "main" && candidate.id !== agentId,
      ),
    [agentsQuery.data?.items, agentId],
  );

  const handleSubmit = () => {
    const text = draft.trim();
    if (!text || sendMutation.isPending) return;
    sendMutation.mutate(text);
  };

  const copyReply = async (item: TeamMessage) => {
    try {
      await navigator.clipboard.writeText(item.content);
      setCopiedId(item.id);
      window.setTimeout(() => {
        setCopiedId((cur) => (cur === item.id ? null : cur));
      }, 1500);
    } catch {
      /* Ignore clipboard unavailability in restricted contexts. */
    }
  };

  if (!agentsLoading && !agent) {
    return (
      <Empty size="lg" className="min-h-full">
        <EmptyHeader>
          <EmptyTitle>
            <h2>Bot not found</h2>
          </EmptyTitle>
          <EmptyDescription>
            {`No bot named "${agentId}" is installed on this workspace.`}
          </EmptyDescription>
        </EmptyHeader>
        <EmptyContent>
          <div className="flex flex-row gap-2">
            <Button
              variant="outline"
              nativeButton={false}
              render={<Link to="/chat" />}
            >
              Back to Dino
            </Button>
          </div>
        </EmptyContent>
      </Empty>
    );
  }

  const noProviders =
    profilesQuery.data !== undefined && profilesQuery.data.length === 0;
  const isWorking =
    ["focused", "researching", "collaborating", "waiting_approval"].includes(
      agent?.mood ?? "",
    ) ||
    messages.some(
      (m) =>
        m.to_agent === agentId &&
        (m.state === "pending" || m.state === "processing"),
    );

  return (
    <div className="relative flex min-h-0 flex-1 flex-col">
      <div className="relative min-h-0 flex-1 overflow-hidden">
        <div className="chat-header-blur" aria-hidden="true" />
        <ConversationTitle name={displayName} />
        <AsyncContent
          pending={activityQuery.isPending}
          error={activityQuery.error}
          retry={activityQuery.refetch}
          pendingTitle={`Loading ${displayName}…`}
          errorTitle={`Unable to load ${displayName}`}
        >
          {messages.length === 0 && pendingRequests.length === 0 ? (
            <Empty className="min-h-full" variant="plain" size="lg">
              <EmptyHeader>
                <EmptyMedia>
                  <AgentAvatar
                    id={agentId}
                    name={displayName}
                    avatar={agent?.avatar}
                    mood={agent?.mood}
                    pendingApprovalCount={agent?.pendingApprovalCount}
                    lastCompletedAt={agent?.lastCompletedAt}
                    size={64}
                  />
                </EmptyMedia>
                <EmptyTitle>
                  <h2>{displayName}</h2>
                </EmptyTitle>
                <EmptyDescription>
                  {agent?.owns ||
                    agent?.description ||
                    "Ready for a direct task."}
                </EmptyDescription>
              </EmptyHeader>
            </Empty>
          ) : (
            <MessageScrollerProvider autoScroll defaultScrollPosition="end">
              <MessageScroller>
                <MessageScrollerViewport
                  id="bot-direct-scroll"
                  aria-label={`${displayName} messages`}
                >
                  <MessageScrollerContent
                    className="mx-auto mt-16 w-full max-w-[816px]"
                    layout="transcript"
                  >
                    {effectiveCursor ? (
                      <div className="my-2 flex flex-col items-center gap-1">
                        <Button
                          type="button"
                          size="sm"
                          variant="outline"
                          disabled={loadingOlder}
                          onClick={() => void loadOlder()}
                        >
                          {loadingOlder
                            ? "Loading earlier…"
                            : "Load earlier messages"}
                        </Button>
                        <ErrorNotice error={olderError} />
                      </div>
                    ) : null}

                    {messages.map((item: TeamMessage, index) => {
                      const prev = index > 0 ? messages[index - 1] : null;
                      const showDayDivider =
                        !prev ||
                        dayKey(prev.created_at) !== dayKey(item.created_at);
                      const fromThisBot = item.from_agent === agentId;
                      const toThisBot = item.to_agent === agentId;
                      const isOperatorSide =
                        toThisBot && isHumanOrMain(item.from_agent);
                      const isDirectReply =
                        fromThisBot && isHumanOrMain(item.to_agent);

                      const side = sideOf(item, agentId);
                      const consecutive =
                        !showDayDivider && side !== "handoff" && prev
                          ? sideOf(prev, agentId) === side
                          : false;
                      const dayDivider = showDayDivider ? (
                        <MessageScrollerItem
                          messageId={`date-${item.id}`}
                          className="mt-1"
                        >
                          <Marker className="justify-center">
                            <MarkerContent>
                              {formatDayHeading(item.created_at)}
                            </MarkerContent>
                          </Marker>
                        </MessageScrollerItem>
                      ) : null;

                      if (!isOperatorSide && !isDirectReply) {
                        const target = fromThisBot
                          ? item.to_agent
                          : item.from_agent;
                        const expanded = Boolean(expandedIds[item.id]);
                        return (
                          <Fragment key={item.id}>
                            {dayDivider}
                            <MessageScrollerItem
                              messageId={item.id}
                              className="mt-1"
                            >
                              <div className="flex flex-col items-center gap-2">
                                <Button
                                  type="button"
                                  variant="ghost"
                                  size="xs"
                                  aria-expanded={expanded}
                                  onClick={() =>
                                    setExpandedIds((cur) => ({
                                      ...cur,
                                      [item.id]: !cur[item.id],
                                    }))
                                  }
                                >
                                  {fromThisBot
                                    ? `Messaged ${target}`
                                    : `Message from ${target}`}
                                  {item.kind ? ` · ${item.kind}` : ""}
                                  <span className="font-mono text-subtle-foreground">
                                    {formatShortTime(item.created_at)}
                                  </span>
                                </Button>
                                {expanded ? (
                                  <div className="direct-handoff-card w-full max-w-lg">
                                    <div className="mb-1 flex items-center justify-between gap-2 text-muted-foreground">
                                      <span>
                                        {item.from_agent} → {item.to_agent} ·{" "}
                                        {formatShortTime(item.created_at)}
                                      </span>
                                      <Link
                                        className="underline hover:text-foreground"
                                        to={
                                          target === "main"
                                            ? "/chat"
                                            : `/chat/${encodeURIComponent(target)}`
                                        }
                                      >
                                        Open{" "}
                                        {target === "main" ? "Dino" : target}
                                      </Link>
                                    </div>
                                    <p className="whitespace-pre-wrap">
                                      {item.content}
                                    </p>
                                  </div>
                                ) : null}
                              </div>
                            </MessageScrollerItem>
                          </Fragment>
                        );
                      }

                      if (isOperatorSide) {
                        const pinned =
                          item.from_agent === "main" ||
                          item.state === "pending" ||
                          item.state === "processing" ||
                          item.state === "failed";
                        return (
                          <Fragment key={item.id}>
                            {dayDivider}
                            <MessageScrollerItem
                              messageId={item.id}
                              consecutive={consecutive}
                              className={consecutive ? undefined : "mt-1"}
                            >
                              <Message align="end">
                                <MessageContent>
                                  <TurnRow align="end" pinned={pinned}>
                                    <Bubble variant="tinted" align="end">
                                      <BubbleContent className="whitespace-pre-wrap">
                                        {item.content}
                                      </BubbleContent>
                                    </Bubble>
                                    <MessageFooter
                                      data-pinned={pinned || undefined}
                                    >
                                      {item.from_agent === "main"
                                        ? "Via Dino · "
                                        : ""}
                                      {item.state === "pending"
                                        ? "Queued"
                                        : item.state === "processing"
                                          ? "Working"
                                          : item.state === "failed"
                                            ? `Failed${item.failure_reason ? `: ${item.failure_reason}` : ""}`
                                            : formatShortTime(item.created_at)}
                                    </MessageFooter>
                                  </TurnRow>
                                </MessageContent>
                              </Message>
                            </MessageScrollerItem>
                          </Fragment>
                        );
                      }

                      return (
                        <Fragment key={item.id}>
                          {dayDivider}
                          <MessageScrollerItem
                            messageId={item.id}
                            consecutive={consecutive}
                            className={consecutive ? undefined : "mt-1"}
                          >
                            <Message align="start">
                              <MessageContent>
                                <TurnRow>
                                  <Bubble variant="default" align="start">
                                    <BubbleContent>
                                      <MarkdownContent content={item.content} />
                                    </BubbleContent>
                                  </Bubble>
                                  <MessageFooter>
                                    <span>
                                      {displayName} ·{" "}
                                      {formatShortTime(item.created_at)}
                                    </span>
                                    <Button
                                      type="button"
                                      variant="ghost"
                                      size="xs"
                                      onClick={() => void copyReply(item)}
                                    >
                                      {copiedId === item.id ? "Copied" : "Copy"}
                                    </Button>
                                  </MessageFooter>
                                </TurnRow>
                              </MessageContent>
                            </Message>
                          </MessageScrollerItem>
                        </Fragment>
                      );
                    })}

                    {pendingRequests.map((req) => (
                      <MessageScrollerItem
                        key={req.requestId}
                        messageId={req.requestId}
                        className="mt-1"
                      >
                        <QuestionForm
                          request={req}
                          conversationKey={["team-activity", "direct", agentId]}
                        />
                      </MessageScrollerItem>
                    ))}
                  </MessageScrollerContent>
                </MessageScrollerViewport>
                <MessageScrollerButton aria-label="Scroll to latest" />
              </MessageScroller>
            </MessageScrollerProvider>
          )}
        </AsyncContent>
      </div>

      <div className="chat-composer mx-auto flex w-full flex-col gap-2">
        {isWorking ? (
          <p role="status" className="px-1 text-sm text-muted-foreground">
            {displayName}{" "}
            {agent?.mood === "waiting_approval"
              ? "is waiting for your approval"
              : agent?.activeTask
                ? `· ${agent.activeTask}`
                : "is working…"}
          </p>
        ) : null}

        {handoffOpen && otherPeers[0]
          ? (() => {
              const defaultPeer = otherPeers[0];
              const selectedPeer =
                otherPeers.find(
                  (p) => p.id === (handoffTarget || defaultPeer.id),
                ) ?? defaultPeer;
              return (
                <section
                  className="direct-handoff-form"
                  aria-label={`Hand off from ${displayName}`}
                >
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-sm font-medium">
                      Hand off from {displayName} to:
                    </span>
                    <Select
                      items={otherPeers.map((peer) => ({
                        value: peer.id,
                        label: peer.name,
                      }))}
                      value={selectedPeer.id}
                      onValueChange={(value) => {
                        if (value) setHandoffTarget(value);
                      }}
                    >
                      <SelectTrigger size="sm" aria-label="Handoff recipient">
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectGroup>
                          {otherPeers.map((peer) => (
                            <SelectItem key={peer.id} value={peer.id}>
                              {peer.name}
                            </SelectItem>
                          ))}
                        </SelectGroup>
                      </SelectContent>
                    </Select>
                    <Button
                      type="button"
                      size="xs"
                      variant="ghost"
                      className="ml-auto"
                      onClick={() => setHandoffOpen(false)}
                    >
                      Cancel
                    </Button>
                  </div>
                  <div className="flex gap-2">
                    <Input
                      type="text"
                      aria-label="Handoff instructions"
                      className="flex-1"
                      placeholder={`Task or context to pass to ${selectedPeer.name}…`}
                      value={handoffMessage}
                      onChange={(e) => setHandoffMessage(e.target.value)}
                    />
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      disabled={
                        !handoffMessage.trim() || handoffMutation.isPending
                      }
                      onClick={() =>
                        handoffMutation.mutate({
                          to: selectedPeer.id,
                          message: handoffMessage.trim(),
                        })
                      }
                    >
                      {handoffMutation.isPending ? "Sending…" : "Send handoff"}
                    </Button>
                  </div>
                  <ErrorNotice error={handoffMutation.error} />
                </section>
              );
            })()
          : null}

        {noProviders ? (
          <p className="px-1 text-sm text-muted-foreground">
            Connect a provider in{" "}
            <Link
              className="underline hover:text-foreground"
              to="/settings?section=providers"
            >
              Settings
            </Link>{" "}
            to wake {displayName} when sending a message.
          </p>
        ) : null}
        <ErrorNotice error={sendMutation.error} />
        <Composer
          label={`Message ${displayName}`}
          placeholder={`Message ${displayName}…`}
          sendLabel={`Send message to ${displayName}`}
          value={draft}
          onValueChange={(next) => {
            setDraft(next);
            writeBotDraft(agentId, next);
          }}
          onSubmit={handleSubmit}
          sending={sendMutation.isPending}
          tools={
            otherPeers.length > 0 ? (
              <Button
                type="button"
                size="xs"
                variant="ghost"
                onClick={() => setHandoffOpen((cur) => !cur)}
              >
                Hand off
              </Button>
            ) : null
          }
        />
      </div>
    </div>
  );
}
