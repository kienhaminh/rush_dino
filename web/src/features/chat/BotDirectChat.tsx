import { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Badge } from "@/components/ui/badge";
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
import {
  InputGroup,
  InputGroupAddon,
  InputGroupButton,
  InputGroupTextarea,
} from "@/components/ui/input-group";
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
import { QuietIcon } from "@/components/QuietIcon";
import { AsyncContent, ErrorNotice } from "@/components/AsyncContent";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import { AgentMoodBadge } from "@/features/agents/AgentMoodBadge";
import { agentKeys, type Agent } from "@/features/agents/api";
import { settingsApi, settingsKeys } from "@/features/settings/api";
import {
  teamActivityApi,
  type TeamMessage,
} from "@/features/team-activity/api";
import { request, segment } from "@/lib/http";
import { MarkdownContent } from "./MarkdownContent";

function formatShortTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return "";
  return date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

function isHumanOrMain(actor: string): boolean {
  return actor === "operator" || actor === "user" || actor === "main";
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
  const [draft, setDraft] = useState("");
  const client = useQueryClient();

  const activityQuery = useQuery({
    queryKey: ["team-activity", "direct", agentId],
    queryFn: ({ signal }) =>
      teamActivityApi.list(agentId, "", null, null, signal),
    refetchInterval: 3000,
    retry: 1,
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

  const messages = useMemo(() => {
    const items = [...(activityQuery.data?.items ?? [])];
    return items.sort((a, b) => a.created_at.localeCompare(b.created_at));
  }, [activityQuery.data?.items]);

  const handleSubmit = () => {
    const text = draft.trim();
    if (!text || sendMutation.isPending) return;
    sendMutation.mutate(text);
  };

  if (!agentsLoading && !agent) {
    return (
      <Empty size="lg" className="min-h-full">
        <EmptyHeader>
          <EmptyTitle>
            <h2>Bot not found</h2>
          </EmptyTitle>
          <EmptyDescription>
            {`No teammate named "${agentId}" is installed on this workspace.`}
          </EmptyDescription>
        </EmptyHeader>
        <EmptyContent>
          <div className="flex flex-row gap-2">
            <Button variant="outline" nativeButton={false} render={<Link to="/chat" />}>
              Back to Dino
            </Button>
            <Button variant="ghost" nativeButton={false} render={<Link to="/agents" />}>
              Browse catalog
            </Button>
          </div>
        </EmptyContent>
      </Empty>
    );
  }

  const displayName = agent?.name ?? agentId;
  const noProviders =
    profilesQuery.data !== undefined && profilesQuery.data.length === 0;

  return (
    <div className="relative flex min-h-0 flex-1 flex-col">
      <div className="chat-floating-header">
        <div className="chat-floating-pill">
          <AgentAvatar id={agentId} name={displayName} size={20} />
          <span className="font-medium text-foreground">{displayName}</span>
          <AgentMoodBadge mood={agent?.mood} title={agent?.activeTask} />
          {agent?.spaceOwner ? (
            <Badge variant="outline">Space: {agent.spaceOwner}</Badge>
          ) : null}
        </div>
      </div>

      <div className="relative min-h-0 flex-1 overflow-hidden">
        <AsyncContent
          pending={activityQuery.isPending}
          error={activityQuery.error}
          retry={activityQuery.refetch}
          pendingTitle={`Loading ${displayName}…`}
          errorTitle={`Unable to load ${displayName}`}
        >
          {messages.length === 0 ? (
            <Empty className="min-h-full" variant="plain" size="lg">
              <EmptyHeader>
                <EmptyMedia>
                  <AgentAvatar id={agentId} name={displayName} size={64} />
                </EmptyMedia>
                <EmptyTitle>
                  <h2>{displayName}</h2>
                </EmptyTitle>
                <EmptyDescription>
                  {agent?.owns || agent?.description || "Ready for a direct task."}
                </EmptyDescription>
              </EmptyHeader>
              <EmptyContent className="w-full max-w-[420px]">
                <div className="flex w-full flex-col gap-2">
                  {[
                    `What is your current status and what can I hand you?`,
                    agent?.owns
                      ? `Help me with: ${agent.owns.split(".")[0]}`
                      : `Review my current workspace and summarize next steps`,
                  ].map((prompt) => (
                    <Button
                      key={prompt}
                      variant="outline"
                      size="row"
                      onClick={() => setDraft(prompt)}
                    >
                      {prompt}
                    </Button>
                  ))}
                </div>
              </EmptyContent>
            </Empty>
          ) : (
            <MessageScrollerProvider autoScroll defaultScrollPosition="end">
              <MessageScroller>
                <MessageScrollerViewport
                  id="bot-direct-scroll"
                  aria-label={`${displayName} messages`}
                >
                  <MessageScrollerContent
                    className="mx-auto w-full max-w-[816px]"
                    layout="transcript"
                  >
                    {messages.map((item: TeamMessage) => {
                      const fromThisBot = item.from_agent === agentId;
                      const toThisBot = item.to_agent === agentId;
                      const isOperatorSide =
                        toThisBot && isHumanOrMain(item.from_agent);
                      const isDirectReply =
                        fromThisBot && isHumanOrMain(item.to_agent);

                      if (!isOperatorSide && !isDirectReply) {
                        const target = fromThisBot
                          ? item.to_agent
                          : item.from_agent;
                        return (
                          <MessageScrollerItem
                            key={item.id}
                            messageId={item.id}
                          >
                            <div className="my-1 flex justify-center">
                              <Badge variant="outline">
                                {fromThisBot
                                  ? `Messaged ${target}`
                                  : `Message from ${target}`}
                              </Badge>
                            </div>
                          </MessageScrollerItem>
                        );
                      }

                      if (isOperatorSide) {
                        return (
                          <MessageScrollerItem
                            key={item.id}
                            messageId={item.id}
                          >
                            <Message align="end">
                              <MessageContent>
                                <Bubble variant="tinted" align="end">
                                  <BubbleContent className="whitespace-pre-wrap">
                                    {item.content}
                                  </BubbleContent>
                                </Bubble>
                                <MessageFooter data-pinned>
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
                              </MessageContent>
                            </Message>
                          </MessageScrollerItem>
                        );
                      }

                      return (
                        <MessageScrollerItem key={item.id} messageId={item.id}>
                          <Message align="start">
                            <MessageContent>
                              <Bubble variant="default" align="start">
                                <BubbleContent>
                                  <MarkdownContent content={item.content} />
                                </BubbleContent>
                              </Bubble>
                              <MessageFooter>
                                {displayName} · {formatShortTime(item.created_at)}
                              </MessageFooter>
                            </MessageContent>
                          </Message>
                        </MessageScrollerItem>
                      );
                    })}
                  </MessageScrollerContent>
                </MessageScrollerViewport>
                <MessageScrollerButton aria-label="Scroll to latest" />
              </MessageScroller>
            </MessageScrollerProvider>
          )}
        </AsyncContent>
      </div>

      <div className="chat-composer mx-auto flex w-full flex-col gap-2">
        {noProviders ? (
          <p className="px-1 text-xs text-muted-foreground">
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
        <InputGroup>
          <InputGroupTextarea
            aria-label={`Message ${displayName}`}
            placeholder={`Message ${displayName}…`}
            value={draft}
            rows={1}
            onChange={(event) => setDraft(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter" && !event.shiftKey) {
                event.preventDefault();
                handleSubmit();
              }
            }}
          />
          <InputGroupAddon align="block-end">
            <span className="text-xs text-muted-foreground">
              {agent?.resolvedModel ?? agent?.modelTier ?? "Default model"}
            </span>
            <InputGroupButton
              variant="default"
              size="icon-sm"
              className="ml-auto"
              aria-label={`Send message to ${displayName}`}
              disabled={!draft.trim() || sendMutation.isPending}
              onClick={handleSubmit}
            >
              <QuietIcon name="up" />
            </InputGroupButton>
          </InputGroupAddon>
        </InputGroup>
      </div>
    </div>
  );
}
