import { ArrowRight } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Bubble, BubbleContent } from "@/components/ui/bubble";
import { Marker, MarkerContent, MarkerIcon } from "@/components/ui/marker";
import { MessageScrollerItem } from "@/components/ui/message-scroller";
import { Spinner } from "@/components/ui/spinner";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import type { Agent } from "@/features/agents/api";
import type { InputRequest, Message } from "@/features/chat/api";
import { MarkdownContent } from "@/features/chat/MarkdownContent";
import { QuestionForm } from "@/features/chat/QuestionForm";
import type { BuildAgentMessage } from "./api";
import { botName, clockTime, operatorText } from "./buildMeta";

export type TimelineEntry =
  | { kind: "chat"; id: string; createdAt: string; message: Message }
  | { kind: "peer"; id: string; createdAt: string; message: BuildAgentMessage };

function senderOf(entry: TimelineEntry): string {
  if (entry.kind === "peer") return `peer:${entry.message.from_agent}`;
  return entry.message.role === "user" ? "user" : "main";
}

/**
 * The centre feed: your messages and Dino's as chat bubbles, the team's
 * hand-offs as a trace (time, bot, "From → To", the message, its scope and
 * proof), then open questions and the working line.
 */
export function BuildMissionFeed({
  timeline,
  agentsById,
  pendingRequests,
  conversationKey,
  working,
  sessionTitle,
}: {
  timeline: TimelineEntry[];
  agentsById: ReadonlyMap<string, Agent>;
  pendingRequests: InputRequest[];
  conversationKey: readonly unknown[];
  working: boolean;
  sessionTitle?: string;
}) {
  return (
    <>
      {timeline.map((entry, index) => {
        const previous = timeline[index - 1];
        return (
          <MessageScrollerItem
            key={entry.id}
            messageId={entry.id}
            consecutive={Boolean(
              previous && senderOf(previous) === senderOf(entry),
            )}
          >
            {entry.kind === "chat" ? (
              <ChatEntry message={entry.message} />
            ) : (
              <PeerEntry message={entry.message} agentsById={agentsById} />
            )}
          </MessageScrollerItem>
        );
      })}

      {pendingRequests.map((request) => (
        <MessageScrollerItem
          key={request.requestId}
          messageId={`req-${request.requestId}`}
        >
          <QuestionForm request={request} conversationKey={conversationKey} />
        </MessageScrollerItem>
      ))}

      {working ? (
        <MessageScrollerItem messageId="working">
          <Marker role="status">
            <MarkerIcon>
              <Spinner />
            </MarkerIcon>
            <MarkerContent>
              Build team is working on {sessionTitle ?? "this session"}…
            </MarkerContent>
          </Marker>
        </MessageScrollerItem>
      ) : null}
    </>
  );
}

function ChatEntry({ message }: { message: Message }) {
  const isUser = message.role === "user";
  if (isUser) {
    return (
      <div className="flex flex-col items-end gap-1">
        <time
          dateTime={message.created_at}
          className="px-1 font-mono text-xs text-subtle-foreground"
        >
          {clockTime(message.created_at)}
        </time>
        <Bubble variant="tinted" align="end" aria-label="You">
          <BubbleContent>
            <MarkdownContent content={operatorText(message.content)} />
          </BubbleContent>
        </Bubble>
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-center gap-2 px-1 text-sm">
        <span className="font-medium text-foreground">Dino</span>
        <span className="text-muted-foreground">to you</span>
        <time
          dateTime={message.created_at}
          className="font-mono text-xs text-subtle-foreground"
        >
          {clockTime(message.created_at)}
        </time>
      </div>
      <Bubble variant="default">
        <BubbleContent>
          <MarkdownContent content={message.content} />
        </BubbleContent>
      </Bubble>
    </div>
  );
}

function PeerEntry({
  message,
  agentsById,
}: {
  message: BuildAgentMessage;
  agentsById: ReadonlyMap<string, Agent>;
}) {
  const sender = agentsById.get(message.from_agent);
  const from = botName(message.from_agent, agentsById);
  const to = botName(message.to_agent, agentsById);
  return (
    <article
      aria-label={`${from} to ${to}`}
      className="grid grid-cols-[2.75rem_1.25rem_minmax(0,1fr)] items-start gap-x-2.5"
    >
      <time
        dateTime={message.created_at}
        className="pt-0.5 text-right font-mono text-xs text-subtle-foreground"
      >
        {clockTime(message.created_at)}
      </time>
      <span className="grid h-5.5 place-items-center">
        <AgentAvatar
          id={message.from_agent}
          name={sender?.name ?? message.from_agent}
          avatar={sender?.avatar}
          size={20}
        />
      </span>
      <div className="flex min-w-0 flex-col gap-1">
        <div className="flex min-h-5.5 flex-wrap items-center gap-1.5 text-sm">
          <span className="font-medium text-foreground">{from}</span>
          <ArrowRight
            className="size-3.5 text-icon"
            strokeWidth={1.75}
            aria-label="to"
          />
          <span className="font-medium text-foreground">{to}</span>
          <Badge variant="outline">{message.kind}</Badge>
          <Badge variant="secondary">{message.state}</Badge>
        </div>
        <div className="w-fit max-w-full rounded-lg bg-item px-3 py-2 text-sm">
          <MarkdownContent content={message.content} />
        </div>
        {message.boundaries ? (
          <p className="font-mono text-xs text-subtle-foreground">
            Scope: {message.boundaries}
          </p>
        ) : null}
        {message.expected_proof ? (
          <p className="text-xs text-subtle-foreground">
            Proof: {message.expected_proof}
          </p>
        ) : null}
      </div>
    </article>
  );
}
