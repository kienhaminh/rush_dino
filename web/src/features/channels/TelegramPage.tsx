import { Fragment, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link, Navigate, useParams, useSearchParams } from "react-router-dom";
import { useIsMobile } from "@/hooks/use-mobile";
import { HeaderIconButton } from "@/app/HeaderIconButton";
import { TelegramInspector } from "./TelegramInspector";
import { Send } from "lucide-react";
import { AsyncContent, EmptyState } from "@/components/AsyncContent";
import { Button } from "@/components/ui/button";
import {
  MessageScrollerProvider,
  MessageScroller,
  MessageScrollerViewport,
  MessageScrollerContent,
  MessageScrollerItem,
  MessageScrollerButton,
} from "@/components/ui/message-scroller";
import { UserTurn, AgentTurn } from "../chat/TurnView";
import { Marker, MarkerContent } from "@/components/ui/marker";
import { conversationTitle } from "./conversationTitle";
import { channelKeys, channelsApi } from "./api";

export function TelegramPage() {
  const { id } = useParams();
  return id ? <TelegramConversation key={id} id={id} /> : <TelegramHome />;
}
function TelegramConversation({ id }: { id: string }) {
  const isMobile = useIsMobile(1024);
  const [desktopOpen, setDesktopOpen] = useState(true);
  const [mobileOpen, setMobileOpen] = useState(false);
  const inspectorOpen = isMobile ? mobileOpen : desktopOpen;
  const setInspectorOpen = isMobile ? setMobileOpen : setDesktopOpen;
  const channels = useQuery({
    queryKey: channelKeys.all,
    queryFn: ({ signal }) => channelsApi.conversations(signal),
  });
  const channel = channels.data?.items.find(
    (c) => c.id === id && c.source === "telegram",
  );
  const pairing = useQuery({
    queryKey: channelKeys.pairing,
    queryFn: ({ signal }) => channelsApi.pairing(signal),
  });
  const conversation = useQuery({
    queryKey: channelKeys.conversation(id),
    queryFn: ({ signal }) => channelsApi.conversation(id, signal),
    enabled: !!channel,
    refetchInterval: 3000,
  });
  const messages =
    conversation.data?.messages.filter(
      (m) =>
        m.content &&
        (m.role === "user" ||
          (m.role === "assistant" && !m.tool_calls?.length)),
    ) ?? [];
  if (channels.isSuccess && !channel)
    return (
      <EmptyState
        title="Channel not found"
        description="Choose a Telegram chat from the sidebar."
      />
    );
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 items-center gap-3 border-b p-4">
        <Send className="size-5 text-muted-foreground" />
        <div className="min-w-0 flex-1">
          <h1 className="truncate text-base font-semibold">
            {channel
              ? conversationTitle(channel, pairing.data?.paired_users)
              : "Telegram"}
          </h1>
          <p className="text-sm text-muted-foreground">
            Messages and replies stay in Telegram.
          </p>
        </div>
        <HeaderIconButton
          label={
            inspectorOpen ? "Hide session details" : "Show session details"
          }
          icon="panelR"
          aria-controls="telegram-session-details"
          aria-expanded={inspectorOpen}
          onClick={() => setInspectorOpen((value) => !value)}
        />
      </div>
      <div className="flex min-h-0 flex-1">
        <div className="flex min-h-0 min-w-0 flex-1 flex-col">
          <AsyncContent
            pending={
              channels.isPending || (!!channel && conversation.isPending)
            }
            error={channels.error ?? conversation.error}
            retry={() => {
              void channels.refetch();
              void conversation.refetch();
            }}
          >
            {conversation.data &&
              (messages.length > 0 ? (
                <MessageScrollerProvider autoScroll defaultScrollPosition="end">
                  <MessageScroller>
                    <MessageScrollerViewport aria-label="Telegram conversation">
                      <MessageScrollerContent
                        className="mx-auto w-full max-w-[816px]"
                        layout="transcript"
                      >
                        {messages.map((m, index, messages) => {
                          const date = new Date(m.created_at);
                          const validDate = !Number.isNaN(date.getTime());
                          const previousDate =
                            index > 0
                              ? new Date(messages[index - 1]!.created_at)
                              : null;
                          const showDate =
                            validDate &&
                            date.toDateString() !==
                              previousDate?.toDateString();
                          return (
                            <Fragment key={m.id}>
                              {showDate && (
                                <MessageScrollerItem messageId={`date-${m.id}`}>
                                  <div className="pt-4 pb-2">
                                    <Marker className="justify-center">
                                      <MarkerContent>
                                        {date.toLocaleDateString(undefined, {
                                          month: "long",
                                          day: "numeric",
                                          year: "numeric",
                                        })}
                                      </MarkerContent>
                                    </Marker>
                                  </div>
                                </MessageScrollerItem>
                              )}
                              <MessageScrollerItem messageId={m.id}>
                                {m.role === "user" ? (
                                  <UserTurn
                                    message={m}
                                    authorLabel="Telegram"
                                  />
                                ) : (
                                  <AgentTurn
                                    message={{ ...m, rich_content: null }}
                                  />
                                )}
                              </MessageScrollerItem>
                            </Fragment>
                          );
                        })}
                        {conversation.data.activeRun && (
                          <MessageScrollerItem messageId="active">
                            <p
                              role="status"
                              className="text-sm text-muted-foreground"
                            >
                              Dino is working…
                            </p>
                          </MessageScrollerItem>
                        )}
                      </MessageScrollerContent>
                    </MessageScrollerViewport>
                    <MessageScrollerButton aria-label="Scroll to latest" />
                  </MessageScroller>
                </MessageScrollerProvider>
              ) : (
                <EmptyState
                  title="No messages yet"
                  description="Send a message in this Telegram chat to start."
                />
              ))}
          </AsyncContent>
        </div>
        {conversation.data && (
          <TelegramInspector
            conversation={conversation.data}
            open={inspectorOpen}
            isMobile={isMobile}
            onClose={() => setInspectorOpen(false)}
          />
        )}
      </div>
    </div>
  );
}

function TelegramHome() {
  const [params] = useSearchParams();
  const conversations = useQuery({
    queryKey: channelKeys.all,
    queryFn: ({ signal }) => channelsApi.conversations(signal),
    refetchInterval: 3000,
  });
  const pairing = useQuery({
    queryKey: channelKeys.pairing,
    queryFn: ({ signal }) => channelsApi.pairing(signal),
    refetchInterval: 3000,
  });
  const first = conversations.data?.items.find((c) => c.source === "telegram");
  if (params.has("settings"))
    return <Navigate to="/settings?section=channels" replace />;
  if (first)
    return (
      <Navigate to={`/chat/telegram/${encodeURIComponent(first.id)}`} replace />
    );
  const paired =
    pairing.data?.state === "paired" || !!pairing.data?.paired_users.length;
  return (
    <AsyncContent
      pending={conversations.isPending || pairing.isPending}
      error={conversations.error ?? pairing.error}
      retry={() => {
        void conversations.refetch();
        void pairing.refetch();
      }}
    >
      <EmptyState
        title={
          paired
            ? "No Telegram conversations yet"
            : "Finish connecting Telegram"
        }
        description={
          paired
            ? "Send your bot a message in Telegram. Your conversation will open here automatically."
            : "Finish pairing your Telegram account in Settings → Channels. Existing bot credentials stay saved."
        }
      >
        <Button
          variant="outline"
          nativeButton={false}
          role="link"
          render={<Link to="/settings?section=channels" />}
        >
          Channel settings
        </Button>
      </EmptyState>
    </AsyncContent>
  );
}
