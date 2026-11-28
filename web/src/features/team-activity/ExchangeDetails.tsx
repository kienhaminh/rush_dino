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
          <div className="team-detail-head">
            <h2>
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
          <p className="team-detail-meta">
            <When value={message.created_at} />
            {message.reply_to_message_id && (
              <>
                {" · "}
                <button
                  className="team-detail-link"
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
                  className="team-detail-link"
                  onClick={() => void detail.refetch()}
                >
                  Retry
                </button>
              </>
            )}
          </p>
          <p className="team-detail-body">{message.content}</p>
          {message.failure_reason && (
            <div role="alert" className="team-detail-failure">
              {message.failure_reason}
            </div>
          )}
          <h3 className="team-detail-replies-title">
            Replies
            <span>{detail.data?.replies.length ?? 0}</span>
          </h3>
          {!detail.data?.replies.length ? (
            <p className="text-xs text-muted-foreground">No replies yet.</p>
          ) : (
            <div className="team-replies">
              {detail.data.replies.map((reply) => (
                <button
                  key={reply.id}
                  className="team-reply"
                  aria-label={`Open reply from ${name(reply.from_agent)}`}
                  onClick={() => select(reply.id)}
                >
                  <span className="team-exchange-head">
                    <span className="team-exchange-parties">
                      {name(reply.from_agent)}
                    </span>
                    {reply.state !== "processed" && (
                      <Status state={reply.state} />
                    )}
                    <span className="team-exchange-time">
                      <When value={reply.created_at} />
                    </span>
                  </span>
                  <span className="team-reply-body">{reply.content}</span>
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
