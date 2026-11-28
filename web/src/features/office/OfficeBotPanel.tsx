import { useEffect, useMemo, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ErrorNotice } from "@/components/AsyncContent";
import { Bubble, BubbleContent } from "@/components/ui/bubble";
import { Composer } from "@/components/ui/composer";
import { StatusDot } from "@/components/ui/status-dot";
import { AgentAvatar } from "@/features/agents/AgentAvatar";
import type { InputRequest, Message } from "@/features/chat/api";
import { watchConversationChanges } from "@/lib/conversationEvents";
import { MarkdownContent } from "@/components/conversation/MarkdownContent";
import { QuestionForm } from "@/components/conversation/QuestionForm";
import { officeApi, officeKeys, type Page } from "./api";
import { newId, pageTitle, stripPageHeader } from "./officeModel";

const FINISHED = ["completed", "failed", "cancelled"];

/** A step line for each tool Main called while answering. */
function Steps({ message }: { message: Message }) {
  if (!message.tool_calls?.length) return null;
  return (
    <>
      {message.tool_calls.map((call, index) => (
        <div
          key={`${message.id}-${index}`}
          className="flex items-center gap-1.5 px-0.5 py-0.5 text-xs text-subtle-foreground"
        >
          <StatusDot status="done" size="sm" />
          Used <span className="font-mono">{call.name}</span>
        </div>
      ))}
    </>
  );
}

/** The panel beside a page: a conversation with Main about it. */
export function OfficeBotPanel({
  page,
  mainName,
}: {
  page: Page;
  mainName: string;
}) {
  const client = useQueryClient();
  const [text, setText] = useState("");
  const conversationId = page.conversationId;
  const scrollRef = useRef<HTMLDivElement>(null);

  const updates = useQuery({
    queryKey: officeKeys.conversation(conversationId ?? ""),
    queryFn: () => officeApi.conversationUpdates(conversationId ?? ""),
    enabled: Boolean(conversationId),
  });

  useEffect(() => {
    if (!conversationId) return;
    const controller = new AbortController();
    watchConversationChanges(
      controller.signal,
      () => {
        void client.invalidateQueries({
          queryKey: officeKeys.conversation(conversationId),
        });
      },
      () => undefined,
      conversationId,
    );
    return () => controller.abort();
  }, [conversationId, client]);

  const messages = useMemo(() => {
    const data = updates.data;
    if (!data) return [];
    const items = data.kind === "snapshot" ? data.messages : data.upserts;
    return items
      .map((item) => item.message)
      .filter(
        (message) => message.role === "user" || message.role === "assistant",
      );
  }, [updates.data]);
  const state = updates.data?.state;
  const pending: InputRequest[] = state?.pendingInputRequests ?? [];
  const activeRun = state?.activeRun;
  const working = Boolean(
    activeRun?.state && !FINISHED.includes(activeRun.state.toLowerCase()),
  );

  useEffect(() => {
    scrollRef.current?.scrollTo({ top: scrollRef.current.scrollHeight });
  }, [messages.length, working]);

  const ask = useMutation({
    mutationFn: (message: string) =>
      officeApi.ask(page.id, {
        message,
        steering:
          working && activeRun?.id
            ? { runId: activeRun.id, requestId: newId() }
            : undefined,
      }),
    onSuccess: async (result) => {
      setText("");
      client.setQueryData(
        officeKeys.page(page.id),
        (current: Page | undefined) =>
          current
            ? { ...current, conversationId: result.page.conversationId }
            : current,
      );
      if (result.page.conversationId) {
        await client.invalidateQueries({
          queryKey: officeKeys.conversation(result.page.conversationId),
        });
      }
    },
  });

  const send = () => {
    const message = text.trim();
    if (!message || ask.isPending) return;
    ask.mutate(message);
  };

  return (
    <aside
      aria-label={`${mainName} on this page`}
      className="flex min-h-0 w-[300px] shrink-0 flex-col border-l border-hair"
    >
      <div className="flex h-11 shrink-0 items-center gap-2 px-3.5">
        <AgentAvatar id="main" size={22} />
        <span className="text-sm font-medium">{mainName}</span>
        <span className="ml-auto text-xs text-subtle-foreground">
          On this page
        </span>
      </div>
      <div
        ref={scrollRef}
        className="flex min-h-0 flex-1 flex-col gap-1.5 overflow-y-auto px-3.5 pt-1 pb-3"
      >
        {messages.length === 0 && !working ? (
          <p className="px-0.5 pt-2 text-sm leading-4.75 text-subtle-foreground">
            Ask {mainName} about “{pageTitle(page.title)}”: a draft, a better
            wording, what is missing. {mainName} reads the page and answers
            here; you make the edits.
          </p>
        ) : null}
        {messages.map((message) =>
          message.role === "user" ? (
            <Bubble
              key={message.id}
              variant="tinted"
              align="end"
              aria-label="You"
            >
              <BubbleContent>{stripPageHeader(message.content)}</BubbleContent>
            </Bubble>
          ) : (
            <div key={message.id} className="flex flex-col gap-1.5">
              <Steps message={message} />
              {message.content.trim() ? (
                <Bubble variant="default" aria-label={mainName}>
                  <BubbleContent>
                    <MarkdownContent content={message.content} />
                  </BubbleContent>
                </Bubble>
              ) : null}
            </div>
          ),
        )}
        {pending.map((request) => (
          <QuestionForm
            key={request.requestId}
            request={request}
            conversationKey={officeKeys.conversation(conversationId ?? "")}
          />
        ))}
        {working ? (
          <div
            role="status"
            className="flex items-center gap-1.5 px-0.5 py-0.5 text-xs text-subtle-foreground"
          >
            <span className="animate-live motion-reduce:animate-none">
              <StatusDot status="running" size="sm" />
            </span>
            {mainName} is working…
          </div>
        ) : null}
        <ErrorNotice error={ask.error || updates.error} />
      </div>
      <div className="shrink-0 px-3 pt-2.5 pb-3">
        <Composer
          label={`Ask ${mainName}`}
          placeholder={working ? `Steer ${mainName}…` : `Ask ${mainName}…`}
          value={text}
          onValueChange={setText}
          onSubmit={send}
          sendLabel={working ? "Steer" : "Send"}
          sending={ask.isPending}
          canSubmit={Boolean(text.trim())}
          rows={1}
        />
      </div>
    </aside>
  );
}
