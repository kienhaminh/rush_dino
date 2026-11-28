import { useEffect, useRef, type KeyboardEvent } from "react";
import { ErrorNotice } from "@/components/AsyncContent";
import { Bubble, BubbleContent } from "@/components/ui/bubble";
import { Composer } from "@/components/ui/composer";
import { Spinner } from "@/components/ui/spinner";
import { StatusDot } from "@/components/ui/status-dot";
import type { InputRequest, Message } from "@/features/chat/api";
import { MarkdownContent } from "@/components/conversation/MarkdownContent";
import { QuestionForm } from "@/components/conversation/QuestionForm";
import { stepLabel, stripDesignHeader } from "./frameModel";

/**
 * Main's chat on this design file: your messages, the tools each reply
 * called as steps, the reply itself, open questions, and the composer.
 */
export function DesignChatPanel({
  botName,
  avatar,
  messages,
  pendingRequests,
  conversationKey,
  working,
  value,
  onValueChange,
  onSend,
  sending,
  error,
}: {
  botName: string;
  avatar: React.ReactNode;
  messages: Message[];
  pendingRequests: InputRequest[];
  conversationKey: readonly unknown[];
  working: boolean;
  value: string;
  onValueChange: (value: string) => void;
  onSend: () => void;
  sending: boolean;
  /** Why the last message was not sent. */
  error?: unknown;
}) {
  const end = useRef<HTMLDivElement>(null);
  useEffect(() => {
    end.current?.scrollIntoView?.({ block: "end" });
  }, [messages.length, working]);

  const handleKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      onSend();
    }
  };

  return (
    <aside
      aria-label={`${botName} in this Space`}
      className="flex min-h-0 flex-1 flex-col border-t border-hair"
    >
      <div className="flex h-11 shrink-0 items-center gap-2 px-3">
        {avatar}
        <span className="text-sm font-medium text-foreground">{botName}</span>
        <span className="ml-auto text-xs text-subtle-foreground">
          {working ? "Working…" : "Main"}
        </span>
      </div>
      <div
        role="log"
        aria-label={`Chat with ${botName}`}
        className="flex min-h-0 flex-1 flex-col gap-1.5 overflow-auto px-3 pt-0.5 pb-2.5"
      >
        {messages.length === 0 && !working ? (
          <p className="py-2 text-xs text-subtle-foreground">
            Ask {botName} to draw a frame, try another option or follow your
            DESIGN.md. The selected page and frame go with your message.
          </p>
        ) : null}
        {messages.map((message) => (
          <ChatMessage key={message.id} message={message} />
        ))}
        {pendingRequests.map((request) => (
          <QuestionForm
            key={request.requestId}
            request={request}
            conversationKey={conversationKey}
          />
        ))}
        {working ? (
          <div
            role="status"
            className="flex items-center gap-1.5 px-0.5 py-0.5 text-xs text-subtle-foreground"
          >
            <Spinner className="size-3" />
            {botName} is working on this file…
          </div>
        ) : null}
        <div ref={end} />
      </div>
      <div className="flex shrink-0 flex-col gap-2 px-3 pt-2.5 pb-3">
        <ErrorNotice error={error} />
        <Composer
          label={`Message ${botName}`}
          placeholder={working ? `Steer ${botName}…` : `Ask ${botName}…`}
          value={value}
          onValueChange={onValueChange}
          onSubmit={onSend}
          submitOnEnter={false}
          textareaProps={{ onKeyDown: handleKeyDown }}
          sendLabel={working ? "Steer" : "Send"}
          sending={sending}
          rows={1}
        />
      </div>
    </aside>
  );
}

function ChatMessage({ message }: { message: Message }) {
  if (message.role === "user") {
    return (
      <Bubble variant="tinted" align="end" aria-label="You">
        <BubbleContent>
          <MarkdownContent content={stripDesignHeader(message.content)} />
        </BubbleContent>
      </Bubble>
    );
  }
  if (message.role !== "assistant") return null;
  const steps = message.tool_calls ?? [];
  const text = message.content.trim();
  return (
    <>
      {steps.map((step, index) => (
        <div
          key={`${message.id}-step-${index}`}
          className="flex items-center gap-1.5 px-0.5 py-0.5 text-xs text-subtle-foreground"
        >
          <StatusDot status="done" />
          {stepLabel(step.name)}
        </div>
      ))}
      {text ? (
        <Bubble className="max-w-[92%]">
          <BubbleContent>
            <MarkdownContent content={text} />
          </BubbleContent>
        </Bubble>
      ) : null}
    </>
  );
}
