import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { AsyncContent } from "@/components/AsyncContent";
import { QuietIcon } from "@/components/QuietIcon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { Agent } from "../agents/api";
import { teamActivityApi, type MessageState } from "./api";
import { exactTime, messageStatus, relativeTime } from "./teamActivity";

function Status({ state }: { state: MessageState }) {
  const status = messageStatus[state];
  return (
    <Badge
      variant={status.badge}
      title={
        state === "processed"
          ? "The receiving agent finished handling this message."
          : undefined
      }
    >
      {status.label}
    </Badge>
  );
}

function When({ value }: { value: string }) {
  return (
    <time dateTime={value} title={relativeTime(value)}>
      {exactTime(value)}
    </time>
  );
}

export function ExchangeDetails({
  id,
  name,
  agents,
  select,
  close,
}: {
  id: string;
  name: (id: string) => string;
  agents: Map<string, Agent>;
  select: (id: string) => void;
  close: () => void;
}) {
  const detail = useQuery({
    queryKey: ["team-activity", "message", id],
    queryFn: ({ signal }) => teamActivityApi.detail(id, signal),
    refetchInterval: 5000,
    refetchIntervalInBackground: false,
    retry: 1,
  });
  const message = detail.data?.message;
  const party = (partyId: string) =>
    partyId === "main" ? (
      <Link className="font-medium hover:underline" to="/chat">
        Dino
      </Link>
    ) : agents.has(partyId) ? (
      <Link
        className="font-medium hover:underline"
        to={`/chat/${encodeURIComponent(partyId)}`}
      >
        {name(partyId)}
      </Link>
    ) : (
      <span className="font-medium break-all">{name(partyId)}</span>
    );
  return (
    <AsyncContent
      pending={detail.isPending}
      error={!message ? detail.error : null}
      retry={() => detail.refetch()}
    >
      {message && (
        <>
          <div className="-mt-1 -mr-2 flex items-center gap-2">
            <h2 className="flex min-w-0 items-center gap-2 text-base font-medium">
              {party(message.from_agent)}
              <span className="text-muted-foreground">→</span>
              {party(message.to_agent)}
            </h2>
            <Status state={message.state} />
            <Button
              aria-label="Close exchange details"
              variant="ghost"
              size="icon-sm"
              className="ml-auto"
              onClick={close}
            >
              <QuietIcon name="close" />
            </Button>
          </div>
          <p className="mt-0.5 font-mono text-xs text-subtle-foreground">
            <When value={message.created_at} />
            {message.reply_to_message_id && (
              <>
                {" · "}
                <button
                  className="cursor-pointer text-foreground underline decoration-hair-strong underline-offset-4 hover:decoration-current"
                  onClick={() => select(message.reply_to_message_id!)}
                >
                  Reply to an earlier message
                </button>
              </>
            )}
            {detail.isError && (
              <>
                {" · "}
                <span role="alert">Updates unavailable</span>{" "}
                <button
                  className="cursor-pointer text-foreground underline decoration-hair-strong underline-offset-4 hover:decoration-current"
                  onClick={() => void detail.refetch()}
                >
                  Retry
                </button>
              </>
            )}
          </p>
          <p className="mt-3 mb-4 text-sm leading-relaxed whitespace-pre-wrap break-words">
            {message.content}
          </p>
          {message.failure_reason && (
            <div role="alert" className="mb-4 text-sm text-destructive">
              {message.failure_reason}
            </div>
          )}
          <h3 className="mb-2 flex items-center gap-2 border-t border-hair pt-3 text-sm font-medium">
            Replies
            <span className="font-mono text-xs font-normal text-subtle-foreground">
              {detail.data?.replies.length ?? 0}
            </span>
          </h3>
          {!detail.data?.replies.length ? (
            <p className="text-xs text-muted-foreground">No replies yet.</p>
          ) : (
            <div className="flex flex-col gap-0.5">
              {detail.data.replies.map((reply) => (
                <button
                  key={reply.id}
                  className="-mx-3 flex cursor-pointer flex-col gap-0.5 rounded-lg px-3 py-2 text-left hover:bg-muted focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
                  aria-label={`Open reply from ${name(reply.from_agent)}`}
                  onClick={() => select(reply.id)}
                >
                  <span className="flex min-w-0 items-center gap-2">
                    <span className="flex min-w-0 items-center gap-1 truncate text-sm font-medium">
                      {name(reply.from_agent)}
                    </span>
                    {reply.state !== "processed" && (
                      <Status state={reply.state} />
                    )}
                    <span className="ml-auto shrink-0 font-mono text-xs text-subtle-foreground">
                      <When value={reply.created_at} />
                    </span>
                  </span>
                  <span className="line-clamp-2 text-sm leading-normal break-words text-foreground opacity-80">
                    {reply.content}
                  </span>
                </button>
              ))}
            </div>
          )}
          {detail.data?.repliesTruncated && (
            <p className="mt-3 text-xs text-muted-foreground">
              Showing the first 100 direct replies. Additional replies remain
              available in the message list.
            </p>
          )}
        </>
      )}
    </AsyncContent>
  );
}
