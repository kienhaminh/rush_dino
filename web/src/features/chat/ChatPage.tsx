import "./ChatMotion.css";
import { useIsMobile } from "@/hooks/use-mobile";
import {
  Fragment,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useQuery } from "@tanstack/react-query";
import { useParams } from "react-router-dom";
import { Badge } from "@/components/ui/badge";
import { agentKeys, agentsApi, type Agent } from "@/features/agents/api";
import { teamActivityApi } from "@/features/team-activity/api";
import { Button } from "@/components/ui/button";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  useMessageScroller,
  MessageScrollerProvider,
  MessageScroller,
  MessageScrollerViewport,
  MessageScrollerContent,
  MessageScrollerItem,
  MessageScrollerButton,
} from "@/components/ui/message-scroller";
import { Marker, MarkerContent } from "@/components/ui/marker";
import { AsyncContent } from "../../components/AsyncContent";
import { HeaderIconButton } from "../../app/HeaderIconButton";
import { PageActions } from "@/components/PageActions";
import { useChat } from "./useChat";
import { EmptyChatState } from "./EmptyChatState";
import { AgentMessageNote } from "./AgentMessageNote";
import {
  groupAgentNotesByMessageIndex,
  type AgentNoteGroup,
} from "./agentMessageNotes";
import { ActiveTurn, AgentTurn, FailureBubble, UserTurn } from "./TurnView";
import { turnLayout } from "./turnLayout";
import { isOutgoingRecorded, type OutgoingMessage } from "./outgoingMessage";
import {
  beginPendingSend,
  savePendingSend,
  usePendingSend,
} from "./usePendingSend";
import { useTurnTrace } from "./useTurnTrace";
import { QuestionForm } from "./QuestionForm";
import { ChatInspector } from "./ChatInspector";
import { BotDirectChat } from "./BotDirectChat";
import { BotProfilePanel } from "./BotProfilePanel";
import { ConversationTitle } from "./ConversationTitle";
import { dinoStatus, liveTeammateCount } from "./dinoStatus";
import { messageOf } from "../../lib/http";
import { isLoopbackHost, useSustainedOffline } from "../../lib/connectionState";
import type { Message } from "./api";
import { type ChatComposerHandle, ChatComposer } from "./ChatComposer";
import "./chat-layout.css";

export function ChatPage() {
  const { agentId: rawAgentId } = useParams<{ agentId?: string }>();
  const activeAgentId =
    rawAgentId && rawAgentId !== "main" ? rawAgentId : undefined;
  const chat = useChat();
  const { conversation, runs, submit } = chat;
  const agentsQuery = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
    refetchInterval: activeAgentId ? 5000 : 15_000,
    refetchIntervalInBackground: false,
    retry: 1,
  });
  const teamActivityQuery = useQuery({
    queryKey: ["team-activity", "chat-notes"],
    queryFn: ({ signal }) =>
      teamActivityApi.list("", "", null, null, signal, { limit: 100 }),
    enabled: !activeAgentId,
    refetchInterval: 10_000,
    refetchIntervalInBackground: false,
    retry: 1,
  });
  const agentLookup = useMemo(
    () =>
      new Map((agentsQuery.data?.items ?? []).map((item) => [item.id, item])),
    [agentsQuery.data?.items],
  );
  const selectedAgent = useMemo(
    () => (activeAgentId ? agentLookup.get(activeAgentId) : undefined),
    [activeAgentId, agentLookup],
  );
  const composerRef = useRef<ChatComposerHandle>(null);
  const [sendScrollRequest, setSendScrollRequest] = useState(0);
  const isMobile = useIsMobile(1024);
  const [mobileInspectorOpen, setMobileInspectorOpen] = useState(false);
  const inspectorVisible = isMobile ? mobileInspectorOpen : true;
  const closeInspector = () => {
    if (isMobile) setMobileInspectorOpen(false);
  };
  useEffect(() => {
    if (!isMobile) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.altKey && event.metaKey && event.code === "Digit0") {
        event.preventDefault();
        setMobileInspectorOpen((value) => !value);
      } else if (
        event.key === "Escape" &&
        inspectorVisible &&
        !document.querySelector('[role="dialog"]')
      ) {
        setMobileInspectorOpen(false);
        document
          .querySelector<HTMLButtonElement>(
            '[aria-controls="chat-runtime-status"]',
          )
          ?.focus();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [isMobile, inspectorVisible]);
  const data = conversation.data;
  const activeRun = data?.activeRun;
  const activeTrace = useTurnTrace(activeRun?.traceId, { live: true });
  const liveTeammates = liveTeammateCount(activeTrace);
  const runStatus = dinoStatus(activeRun, liveTeammates);
  const messages = useMemo(
    () =>
      data?.messages.filter(
        (m) =>
          ["user", "assistant"].includes(m.role) &&
          m.content &&
          !m.tool_calls?.length,
      ) ?? [],
    [data?.messages],
  );
  const layout = useMemo(
    () => turnLayout(messages, activeRun?.traceId),
    [messages, activeRun?.traceId],
  );
  const agentNotesByIndex = useMemo(
    () =>
      groupAgentNotesByMessageIndex(
        messages,
        teamActivityQuery.data?.items ?? [],
      ),
    [messages, teamActivityQuery.data?.items],
  );
  const latest = runs.data?.items?.[0];
  const pendingSend = usePendingSend();
  const outgoing =
    pendingSend &&
    !isOutgoingRecorded(pendingSend, messages, pendingSend.run?.traceId)
      ? pendingSend
      : null;
  useEffect(() => {
    if (pendingSend && !outgoing && !conversation.isFetching)
      savePendingSend(null);
  }, [pendingSend, outgoing, conversation.isFetching]);
  const submittedRun = pendingSend?.run;
  const outgoingRun = latest?.id === submittedRun?.id ? latest : submittedRun;
  const runFailed =
    outgoingRun?.state === "failed" || outgoingRun?.state === "aborted";
  const sendError =
    (pendingSend?.state === "failed" || pendingSend?.state === "unconfirmed"
      ? pendingSend.error || "Delivery could not be confirmed"
      : null) ??
    (runFailed
      ? outgoingRun.error || "Run ended before the message was saved"
      : null);
  const awaitingMessage = !!outgoing && !sendError;
  const onSend = useCallback(
    (body: OutgoingMessage["body"]) => {
      const settled = beginPendingSend({
        body,
        createdAt: new Date().toISOString(),
        previousIds: new Set(messages.map((message) => message.id)),
      });
      setSendScrollRequest((request) => request + 1);
      return settled;
    },
    [messages],
  );
  const pickDraft = useCallback(
    (text: string) => composerRef.current?.pickDraft(text),
    [],
  );
  const handleSendAgain = () => {
    const last = [...messages].reverse().find((m) => m.role === "user");
    if (last) {
      composerRef.current?.send(
        last.content,
        latest?.selectedSkills?.map((skill) => skill.name) ?? [],
      );
    }
  };
  const browserOffline = !chat.online && !isLoopbackHost();
  const conversationOffline = useSustainedOffline({
    isError: conversation.isError,
    isFetching: conversation.isFetching,
    hasData: !!conversation.data,
    errorUpdateCount: conversation.errorUpdateCount,
    dataUpdatedAt: conversation.dataUpdatedAt,
    threshold: 2,
  });
  const connectionLost =
    browserOffline ||
    conversationOffline ||
    (chat.profiles.isError && !chat.profiles.isFetching && !chat.profiles.data) ||
    (chat.config.isError && !chat.config.isFetching && !chat.config.data);
  return (
    <div className="chat-workspace flex min-h-0 flex-1">
      <div className="relative flex min-w-0 min-h-0 flex-1 flex-col">
        <h1 className="sr-only">
          {activeAgentId
            ? `${selectedAgent?.name ?? activeAgentId} conversation`
            : "Dino conversation"}
        </h1>
        <Badge variant="secondary" role="status" className="sr-only">
          {connectionLost
            ? "Offline"
            : submit.isPending
              ? "Submitting…"
              : activeRun
                ? runStatus.label
                : "Ready"}
        </Badge>
        {isMobile ? (
          <PageActions at="controls">
            <HeaderIconButton
              label={
                inspectorVisible
                  ? activeAgentId
                    ? "Hide bot details"
                    : "Hide runtime status"
                  : activeAgentId
                    ? "Show bot details"
                    : "Show runtime status"
              }
              hint="Runtime status (⌥⌘0)"
              icon="panelR"
              aria-controls="chat-runtime-status"
              aria-expanded={inspectorVisible}
              onClick={() => setMobileInspectorOpen((v) => !v)}
            />
          </PageActions>
        ) : null}
        {activeAgentId ? (
          <BotDirectChat
            key={activeAgentId}
            agentId={activeAgentId}
            agent={selectedAgent}
            agentsLoading={agentsQuery.isPending}
          />
        ) : (
          <AsyncContent
            pendingTitle="Loading your conversation…"
            errorTitle="Chat couldn’t connect"
            pending={conversation.isPending}
            error={!data ? conversation.error : null}
            retry={conversation.refetch}
          >
            {data && (
              <>
                <div className="relative min-h-0 flex-1 overflow-hidden">
                  <div className="chat-header-blur" aria-hidden="true" />
                  <ConversationTitle name="Dino" />
                  {messages.length === 0 &&
                  !data.olderCursor &&
                  !outgoing &&
                  !activeRun ? (
                    <ScrollArea
                      className="size-full"
                      viewportProps={{
                        "aria-label": "Conversation start",
                      }}
                    >
                      {data.pendingInputRequests.length === 0 ? (
                        <EmptyChatState onPick={pickDraft} />
                      ) : (
                        <div className="mx-auto flex w-full max-w-[816px] flex-col gap-4 px-6 pt-16 pb-6 max-md:px-4">
                          {data.pendingInputRequests.map((r) => (
                            <QuestionForm key={r.requestId} request={r} />
                          ))}
                        </div>
                      )}
                    </ScrollArea>
                  ) : (
                    <MessageScrollerProvider
                      autoScroll
                      defaultScrollPosition="end"
                    >
                      <ScrollOnSend request={sendScrollRequest} />
                      <MessageScroller>
                        {data.olderCursor && (
                          <div className="flex shrink-0 flex-col items-center gap-1 pt-14 pb-1">
                            <Button
                              variant="ghost"
                              size="sm"
                              disabled={chat.history.isPending}
                              onClick={() => chat.history.mutate()}
                            >
                              {chat.history.isPending
                                ? "Loading earlier messages…"
                                : "Load earlier messages"}
                            </Button>
                            {chat.history.isError && (
                              <p
                                role="alert"
                                className="text-sm text-destructive"
                              >
                                {messageOf(chat.history.error)}
                              </p>
                            )}
                          </div>
                        )}
                        <MessageScrollerViewport
                          id="cscroll"
                          aria-label="Main conversation"
                          preserveScrollOnPrepend
                        >
                          <MessageScrollerContent
                            className={
                              data.olderCursor
                                ? "mx-auto mt-2 w-full max-w-[816px]"
                                : "mx-auto mt-16 w-full max-w-[816px]"
                            }
                            layout="transcript"
                          >
                            <MessageList
                              messages={messages}
                              layout={layout}
                              agentNotesByIndex={agentNotesByIndex}
                              agents={agentLookup}
                            />
                            {outgoing && (
                              <MessageScrollerItem
                                messageId="outgoing"
                                className="mt-1"
                              >
                                <UserTurn
                                  key={outgoing.id}
                                  message={{
                                    id: "outgoing",
                                    role: "user",
                                    content: outgoing.body.message,
                                    created_at: outgoing.createdAt,
                                  }}
                                  sending={awaitingMessage && !activeRun}
                                  error={sendError ?? undefined}
                                  unconfirmed={outgoing.state === "unconfirmed"}
                                  onRetry={() =>
                                    composerRef.current?.send(
                                      outgoing.body.message,
                                      outgoing.body.skillNames,
                                      outgoing.state === "unconfirmed" ||
                                        activeRun?.id ===
                                          outgoing.body.steering?.runId
                                        ? outgoing.body.steering
                                        : undefined,
                                      {
                                        profileId: outgoing.body.profileId,
                                        model: outgoing.body.model,
                                      },
                                    )
                                  }
                                  onDismiss={
                                    !submit.isPending && !activeRun
                                      ? () => savePendingSend(null)
                                      : undefined
                                  }
                                  onCopyToComposer={
                                    sendError ? pickDraft : undefined
                                  }
                                />
                              </MessageScrollerItem>
                            )}
                            {activeRun && (
                              <MessageScrollerItem
                                messageId="working"
                                className="mt-1"
                              >
                                <ActiveTurn traceId={activeRun.traceId} />
                              </MessageScrollerItem>
                            )}
                            {!activeRun &&
                              latest?.state === "failed" &&
                              !(outgoing && runFailed) && (
                                <MessageScrollerItem
                                  messageId="failure"
                                  className="mt-1"
                                >
                                  <FailureBubble
                                    error={latest.error ?? undefined}
                                    onSendAgain={handleSendAgain}
                                  />
                                </MessageScrollerItem>
                              )}
                            {data.pendingInputRequests.map((r) => (
                              <MessageScrollerItem
                                key={r.requestId}
                                messageId={r.requestId}
                                className="mt-1"
                              >
                                <QuestionForm request={r} />
                              </MessageScrollerItem>
                            ))}
                          </MessageScrollerContent>
                        </MessageScrollerViewport>
                        <MessageScrollerButton aria-label="Scroll to latest" />
                      </MessageScroller>
                    </MessageScrollerProvider>
                  )}
                </div>
                <ChatComposer
                  ref={composerRef}
                  chat={chat}
                  awaitingMessage={awaitingMessage}
                  unresolvedSend={!!outgoing}
                  activeRun={activeRun}
                  connectionLost={connectionLost}
                  reconnecting={
                    conversation.isFetching ||
                    chat.profiles.isFetching ||
                    chat.config.isFetching
                  }
                  onReconnect={() => {
                    void conversation.refetch();
                    void chat.profiles.refetch();
                    void chat.config.refetch();
                  }}
                  runError={
                    latest?.state === "failed" &&
                    latest.error &&
                    !messages.length &&
                    !outgoing
                      ? new Error(latest.error)
                      : null
                  }
                  onSend={onSend}
                />
              </>
            )}
          </AsyncContent>
        )}
      </div>
      {activeAgentId ? (
        <BotProfilePanel
          agent={selectedAgent}
          agentsLoading={agentsQuery.isPending}
          open={inspectorVisible}
          isMobile={isMobile}
          onClose={closeInspector}
        />
      ) : (
        <ChatInspector
          open={inspectorVisible}
          isMobile={isMobile}
          conversation={data}
          liveTeammates={liveTeammates}
          onClose={closeInspector}
        />
      )}
    </div>
  );
}

function ScrollOnSend({ request }: { request: number }) {
  const { scrollToEnd } = useMessageScroller();
  useEffect(() => {
    if (request > 0) scrollToEnd({ behavior: "instant" });
  }, [request, scrollToEnd]);
  return null;
}

function localDateKey(date: Date): string {
  return `${date.getFullYear()}-${date.getMonth()}-${date.getDate()}`;
}

function formatDateSeparator(isoString: string, today: Date): string | null {
  const date = new Date(isoString);
  if (Number.isNaN(date.getTime())) return null;

  const todayKey = localDateKey(today);
  if (localDateKey(date) === todayKey) return "Today";

  const yesterday = new Date(today);
  yesterday.setDate(yesterday.getDate() - 1);
  if (localDateKey(date) === localDateKey(yesterday)) return "Yesterday";

  const options: Intl.DateTimeFormatOptions = { month: "long", day: "numeric" };
  if (date.getFullYear() !== today.getFullYear()) options.year = "numeric";
  return new Intl.DateTimeFormat(undefined, options).format(date);
}

function MessageList({
  messages,
  layout,
  agentNotesByIndex,
  agents,
}: {
  messages: Message[];
  layout: ReturnType<typeof turnLayout>;
  agentNotesByIndex: Map<number, AgentNoteGroup[]>;
  agents: Map<string, Agent>;
}) {
  const today = new Date();
  let previous: string | null = null;
  return messages.map((message, index) => {
    const traceId = layout.traceIds.get(index) ?? null;
    const notes = agentNotesByIndex.get(index);
    const date = new Date(message.created_at);
    const key = Number.isNaN(date.getTime()) ? null : localDateKey(date);
    const separator =
      key && key !== previous
        ? formatDateSeparator(message.created_at, today)
        : null;
    if (key) previous = key;
    return (
      <Fragment key={message.id}>
        {separator && (
          <MessageScrollerItem
            messageId={`date-${message.id}`}
            className="mt-1"
          >
            <Marker className="justify-center">
              <MarkerContent>{separator}</MarkerContent>
            </Marker>
          </MessageScrollerItem>
        )}
        <MessageScrollerItem
          messageId={message.id}
          consecutive={layout.consecutive.has(index)}
          className={layout.consecutive.has(index) ? undefined : "mt-1"}
        >
          {message.role === "user" ? (
            <UserTurn message={message} />
          ) : (
            <AgentTurn message={message} traceId={traceId} />
          )}
        </MessageScrollerItem>
        {notes?.map((group) => (
          <MessageScrollerItem key={group.id} messageId={group.id}>
            <AgentMessageNote
              targetAgentIds={group.targetAgentIds}
              items={group.items}
              agents={agents}
            />
          </MessageScrollerItem>
        ))}
      </Fragment>
    );
  });
}
