import { useQuery } from "@tanstack/react-query";
import { ArrowRight, CircleCheck } from "lucide-react";
import { Fragment, useState } from "react";
import { Badge } from "@/components/ui/badge";
import { Bubble, BubbleContent } from "@/components/ui/bubble";
import { Marker, MarkerContent, MarkerIcon } from "@/components/ui/marker";
import { MessageScrollerItem } from "@/components/ui/message-scroller";
import { Spinner } from "@/components/ui/spinner";
import { StatusDot } from "@/components/ui/status-dot";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import type { Agent } from "@/features/agents/api";
import type { BotTask } from "@/features/board/api";
import {
  statusLabel as taskStatusLabel,
  statusTone as taskStatusTone,
} from "@/features/board/taskMeta";
import type { InputRequest, Message } from "@/features/chat/api";
import { MarkdownContent } from "@/features/chat/MarkdownContent";
import { QuestionForm } from "@/features/chat/QuestionForm";
import { buildApi, buildKeys, type BuildAgentMessage } from "./api";
import {
  botName,
  clockTime,
  operatorText,
  pullRequestFacts,
  resultEntryId,
  workItemsDone,
} from "./buildMeta";

export type TimelineEntry =
  | { kind: "chat"; id: string; createdAt: string; message: Message }
  | { kind: "peer"; id: string; createdAt: string; message: BuildAgentMessage };

function senderOf(entry: TimelineEntry): string {
  if (entry.kind === "peer") return `peer:${entry.message.from_agent}`;
  return entry.message.role === "user" ? "user" : "main";
}

/**
 * The centre feed shows outcomes, not steps: your messages and Dino's as
 * chat, the session's work items under your first message, the team's
 * hand-offs as numbered posts cut to two lines, and Dino's last reply as the
 * Result with the pull request's proof; then open questions and the working
 * line. See docs/features/spaces.md#the-thread.
 */
export function BuildMissionFeed({
  timeline,
  agentsById,
  tasks = [],
  sessionId,
  pendingRequests,
  conversationKey,
  working,
  sessionTitle,
}: {
  timeline: TimelineEntry[];
  agentsById: ReadonlyMap<string, Agent>;
  /** The session's board cards, shown as Work items. */
  tasks?: readonly BotTask[];
  /** A Build Session's id: Dino's last reply then shows as its Result. */
  sessionId?: string;
  pendingRequests: InputRequest[];
  conversationKey: readonly unknown[];
  working: boolean;
  sessionTitle?: string;
}) {
  const resultId = sessionId ? resultEntryId(timeline, working) : null;
  const firstPromptIndex = timeline.findIndex(
    (entry) => entry.kind === "chat" && entry.message.role === "user",
  );
  const workItems =
    tasks.length > 0 ? (
      <MessageScrollerItem messageId="work-items">
        <WorkItems tasks={tasks} agentsById={agentsById} />
      </MessageScrollerItem>
    ) : null;
  const postNumbers = new Map<string, number>();
  for (const entry of timeline) {
    if (entry.kind === "peer") postNumbers.set(entry.id, postNumbers.size + 1);
  }
  return (
    <>
      {firstPromptIndex === -1 ? workItems : null}
      {timeline.map((entry, index) => {
        const previous = timeline[index - 1];
        return (
          <Fragment key={entry.id}>
            <MessageScrollerItem
              messageId={entry.id}
              consecutive={Boolean(
                previous && senderOf(previous) === senderOf(entry),
              )}
            >
              {entry.kind === "peer" ? (
                <PeerPost
                  message={entry.message}
                  number={postNumbers.get(entry.id) ?? 0}
                  agentsById={agentsById}
                />
              ) : entry.id === resultId ? (
                <ResultCard
                  message={entry.message}
                  sessionId={sessionId ?? ""}
                />
              ) : (
                <ChatEntry message={entry.message} />
              )}
            </MessageScrollerItem>
            {index === firstPromptIndex ? workItems : null}
          </Fragment>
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

/** The session's board cards: what each is, who holds it and where it is. */
function WorkItems({
  tasks,
  agentsById,
}: {
  tasks: readonly BotTask[];
  agentsById: ReadonlyMap<string, Agent>;
}) {
  return (
    <section
      aria-labelledby="build-work-items"
      className="flex flex-col gap-1.5"
    >
      <h3
        id="build-work-items"
        className="flex items-center gap-2 px-1 text-xs font-medium text-subtle-foreground"
      >
        Work items
        <span className="font-normal">
          {workItemsDone(tasks)} of {tasks.length} done
        </span>
      </h3>
      <ol
        aria-label="Work items"
        className="flex flex-col divide-y divide-border rounded-lg bg-item p-1"
      >
        {tasks.map((task) => (
          <li
            key={task.id}
            className="grid grid-cols-[0.5rem_minmax(0,1fr)_auto_auto] items-center gap-x-2.5 px-2.5 py-1.5 text-sm"
          >
            <StatusDot status={taskStatusTone[task.status]} />
            <span className="truncate text-foreground" title={task.title}>
              {task.title}
            </span>
            {task.assignedAgent ? (
              <span className="flex items-center gap-1.5 text-muted-foreground">
                <AgentAvatar
                  id={task.assignedAgent}
                  name={botName(task.assignedAgent, agentsById)}
                  avatar={agentsById.get(task.assignedAgent)?.avatar}
                  size={18}
                />
                {botName(task.assignedAgent, agentsById)}
              </span>
            ) : (
              <span className="text-subtle-foreground">Unassigned</span>
            )}
            <span className="text-xs whitespace-nowrap text-muted-foreground">
              {taskStatusLabel(task.status)}
            </span>
          </li>
        ))}
      </ol>
    </section>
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

/** Long enough that two lines may not hold it. */
const POST_CLAMP_CHARS = 160;

function PeerPost({
  message,
  number,
  agentsById,
}: {
  message: BuildAgentMessage;
  number: number;
  agentsById: ReadonlyMap<string, Agent>;
}) {
  const [open, setOpen] = useState(false);
  const sender = agentsById.get(message.from_agent);
  const from = botName(message.from_agent, agentsById);
  const to = botName(message.to_agent, agentsById);
  const long =
    message.content.length > POST_CLAMP_CHARS || message.content.includes("\n");
  return (
    <article
      aria-label={`#${number} ${from} to ${to}`}
      className="grid grid-cols-[1.5rem_minmax(0,1fr)] items-start gap-x-2.5 rounded-md px-1 py-1"
    >
      <AgentAvatar
        id={message.from_agent}
        name={sender?.name ?? message.from_agent}
        avatar={sender?.avatar}
        size={24}
      />
      <div className="flex min-w-0 flex-col gap-0.5">
        <div className="flex min-h-6 min-w-0 items-center gap-1.5 text-sm">
          <span className="font-medium text-foreground">{from}</span>
          <ArrowRight
            className="size-3.5 shrink-0 text-icon"
            strokeWidth={1.75}
            aria-label="to"
          />
          <span className="truncate font-medium text-foreground">{to}</span>
          <Badge variant="outline">{message.kind}</Badge>
          <span className="ml-auto font-mono text-xs text-subtle-foreground tabular-nums">
            #{number}
          </span>
        </div>
        <div
          className={
            open
              ? "text-sm text-foreground"
              : "line-clamp-2 text-sm text-foreground"
          }
        >
          <MarkdownContent content={message.content} />
        </div>
        {long ? (
          <button
            type="button"
            aria-expanded={open}
            onClick={() => setOpen((value) => !value)}
            className="w-fit text-xs text-subtle-foreground hover:text-foreground"
          >
            {open ? "Show less" : "Show all"}
          </button>
        ) : null}
      </div>
    </article>
  );
}

/** Dino's report once the team is done, with the pull request as its proof. */
function ResultCard({
  message,
  sessionId,
}: {
  message: Message;
  sessionId: string;
}) {
  const gitQuery = useQuery({
    queryKey: buildKeys.sessionGit(sessionId),
    queryFn: () => buildApi.getSessionGit(sessionId),
    enabled: Boolean(sessionId),
  });
  const pullRequest = gitQuery.data?.pullRequest;
  const facts =
    pullRequest?.state === "found" ? pullRequestFacts(pullRequest.pr) : [];
  return (
    <section
      aria-label="Result"
      className="flex flex-col gap-2.5 rounded-lg border border-border bg-card px-4 py-3.5"
    >
      <div className="flex items-center gap-2 text-sm">
        <span className="font-medium text-foreground">Dino</span>
        <span className="text-muted-foreground">Result</span>
        <time
          dateTime={message.created_at}
          className="font-mono text-xs text-subtle-foreground"
        >
          {clockTime(message.created_at)}
        </time>
        <CircleCheck
          className="ml-auto size-4 text-success"
          strokeWidth={1.75}
          aria-hidden
        />
      </div>
      <MarkdownContent content={message.content} />
      {facts.length > 0 ? (
        <ul aria-label="Proof" className="flex flex-wrap gap-1.5">
          {facts.map((fact) => (
            <li
              key={fact.label}
              className="flex h-6 items-center gap-1.5 rounded-full bg-item px-2.5 text-xs text-muted-foreground"
            >
              <StatusDot status={fact.tone} size="sm" />
              {fact.label}
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  );
}
