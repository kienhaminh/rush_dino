import { useEffect, useRef, useState } from "react";
import { ArrowUp, Square } from "lucide-react";
import {
  AsyncContent,
  EmptyState,
  ErrorNotice,
} from "../../components/AsyncContent";
import { useChat } from "./useChat";
import { QuestionForm } from "./QuestionForm";

const draftKey = "rushdino-web-draft-v1";
export function ChatPage() {
  const { conversation, profiles, runs, submit, abort } = useChat();
  const [draft, setDraft] = useState(
    () => sessionStorage.getItem(draftKey) ?? "",
  );
  const [profileId, setProfileId] = useState("");
  const [model, setModel] = useState("");
  const transcript = useRef<HTMLDivElement>(null);
  const follow = useRef(true);
  const data = conversation.data;
  const activeRun = data?.activeRun;
  useEffect(() => {
    sessionStorage.setItem(draftKey, draft);
  }, [draft]);
  useEffect(() => {
    if (follow.current && transcript.current)
      transcript.current.scrollTop = transcript.current.scrollHeight;
  }, [data?.messages]);
  const messages =
    data?.messages.filter(
      (m) => ["user", "assistant"].includes(m.role) && m.content,
    ) ?? [];
  const latest = runs.data?.items[0];
  const busy = submit.isPending || !!activeRun;
  async function send() {
    const message = draft.trim();
    if (!message || busy) return;
    try {
      await submit.mutateAsync({
        message,
        ...(profileId ? { profileId } : {}),
        ...(model.trim() ? { model: model.trim() } : {}),
      });
      setDraft((current) => (current === draft ? "" : current));
    } catch {
      /* Mutation error is rendered beside the composer; keep the draft. */
    }
  }
  return (
    <div className="chat-page">
      <div className="chat-header">
        <div>
          <strong>Main</strong>
          <span className="muted"> · Your local AI workspace</span>
        </div>
        <span className="run-status" role="status">
          {submit.isPending
            ? "Submitting…"
            : activeRun?.state.replaceAll("_", " ")}
        </span>
        {activeRun ? (
          <button
            disabled={abort.isPending}
            onClick={() => abort.mutate(activeRun.id)}
          >
            <Square size={12} />
            Stop run
          </button>
        ) : null}
      </div>
      <AsyncContent
        pending={conversation.isPending}
        error={!data ? conversation.error : null}
        retry={conversation.refetch}
      >
        {data ? (
          <>
            <div
              className="transcript"
              ref={transcript}
              onScroll={() => {
                const node = transcript.current;
                if (node)
                  follow.current =
                    node.scrollHeight - node.scrollTop - node.clientHeight <
                    100;
              }}
              aria-label="Main conversation"
            >
              {messages.length ? (
                messages.map((message) => (
                  <article
                    className={`message ${message.role}`}
                    key={message.id}
                  >
                    <div className="message-author">
                      {message.role === "user" ? "You" : "Main"}
                    </div>
                    <div className="message-content">{message.content}</div>
                  </article>
                ))
              ) : (
                <EmptyState
                  title="What shall we work on?"
                  description="Talk to Main, start a project, or ask your team for help."
                />
              )}
            </div>
            {conversation.isError ? (
              <p className="connection-warning" role="status">
                Connection interrupted. Reconnecting…
              </p>
            ) : null}
            <div className="questions">
              {data.pendingInputRequests.map((request) => (
                <QuestionForm key={request.requestId} request={request} />
              ))}
            </div>
            <div className="chat-errors">
              <ErrorNotice
                error={
                  submit.error ??
                  abort.error ??
                  (latest?.state === "failed" && latest.error
                    ? new Error(latest.error)
                    : null)
                }
              />
            </div>
            <form
              className="composer"
              onSubmit={(event) => {
                event.preventDefault();
                void send();
              }}
            >
              <textarea
                aria-label="Message Main"
                placeholder="Message Main…"
                value={draft}
                onChange={(event) => setDraft(event.target.value)}
                rows={3}
                maxLength={100000}
                onKeyDown={(event) => {
                  if (
                    event.key === "Enter" &&
                    !event.shiftKey &&
                    !event.nativeEvent.isComposing
                  ) {
                    event.preventDefault();
                    void send();
                  }
                }}
              />
              <div className="composer-toolbar">
                <select
                  aria-label="Provider"
                  value={profileId}
                  onChange={(event) => setProfileId(event.target.value)}
                >
                  <option value="">Automatic provider</option>
                  {profiles.data?.map((p) => (
                    <option value={p.id} key={p.id}>
                      {p.name}
                    </option>
                  ))}
                </select>
                <input
                  aria-label="Model override"
                  placeholder="Provider default model"
                  value={model}
                  onChange={(event) => setModel(event.target.value)}
                />
                <button
                  className="primary"
                  disabled={busy || !draft.trim()}
                  aria-label="Send message"
                >
                  <ArrowUp size={17} />
                  <span>Send</span>
                </button>
              </div>
            </form>
            <p className="composer-hint">
              Enter to send · Shift + Enter for a new line
            </p>
          </>
        ) : null}
      </AsyncContent>
    </div>
  );
}
