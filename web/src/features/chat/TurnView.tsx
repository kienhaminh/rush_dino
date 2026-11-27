import { useEffect, useRef, useState, type ReactNode } from "react";
import { AlertCircle, Check, Copy, RotateCw } from "lucide-react";
import { cn } from "@/lib/utils";
import { MessageTraceButton } from "./MessageTrace";
import { shortRunError } from "./runError";
import { CodeBlock } from "./CodeBlock";
import { MarkdownContent } from "./MarkdownContent";
import type { Message as ChatMessage } from "./api";
import {
  Message,
  MessageContent,
  MessageFooter,
} from "@/components/ui/message";
import { Bubble, BubbleContent } from "@/components/ui/bubble";
import { Button } from "@/components/ui/button";
import { Alert, AlertAction, AlertDescription } from "@/components/ui/alert";
import { Spinner } from "@/components/ui/spinner";

function formatTime(isoString?: string): string {
  if (!isoString) return "";
  try {
    const date = new Date(isoString);
    if (isNaN(date.getTime())) return "";
    return date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  } catch {
    return "";
  }
}

export function UserTurn({
  message,
  authorLabel = "You",
  onCopyToComposer,
  sending,
  error,
  onRetry,
  onDismiss,
  unconfirmed = false,
  compactActions = false,
}: {
  message: ChatMessage;
  authorLabel?: string;
  onCopyToComposer?: (content: string) => void;
  /** Shown before the server has the message. */
  sending?: boolean;
  /** Why the message was not sent; it then offers Retry. */
  error?: string;
  onRetry?: () => void;
  onDismiss?: () => void;
  unconfirmed?: boolean;
  compactActions?: boolean;
}) {
  const time = formatTime(message.created_at);
  const failed = error !== undefined;
  const [confirmRetry, setConfirmRetry] = useState(false);

  return (
    <Message align="end" tabIndex={compactActions ? 0 : undefined}>
      <MessageContent>
        <TurnRow align="end" pinned={sending || failed}>
          <Bubble variant="tinted" align="end">
            <BubbleContent
              role="article"
              aria-label={`${authorLabel}: ${message.content}`}
              className="whitespace-pre-wrap"
            >
              {message.content}
            </BubbleContent>
          </Bubble>
          {/* A message still sending, or not sent, keeps its footer in view. */}
          <MessageFooter
            compact={compactActions}
            data-pinned={sending || failed || undefined}
          >
            {sending && <span role="status">Sending…</span>}
            {failed && (
              <span
                role="alert"
                className="flex min-w-0 items-center gap-1 text-destructive"
                title={error}
              >
                <AlertCircle
                  className="size-[12px] shrink-0"
                  aria-hidden="true"
                />
                <span className="truncate">
                  {unconfirmed ? "Not confirmed" : "Not sent"} ·{" "}
                  {shortRunError(error)}
                </span>
              </span>
            )}
            {failed && onRetry && (
              <Button
                variant="ghost"
                size="xs"
                onClick={() =>
                  unconfirmed ? setConfirmRetry(true) : onRetry()
                }
              >
                <RotateCw data-icon="inline-start" />
                Retry
              </Button>
            )}
            {failed && onDismiss && (
              <Button variant="ghost" size="xs" onClick={onDismiss}>
                Dismiss
              </Button>
            )}
            {!sending && !failed && time && <span>{time}</span>}
            <CopyButton content={message.content} />
            <MessageTraceButton traceId={message.traceId} />
            {onCopyToComposer && (
              <Button
                variant="ghost"
                size="icon-xs"
                onClick={() => onCopyToComposer(message.content)}
                aria-label="Copy to composer"
                title="Copy to composer"
              >
                <Copy />
              </Button>
            )}
          </MessageFooter>
        </TurnRow>
        {confirmRetry && unconfirmed && (
          <Alert appearance="inline">
            <AlertDescription>
              This message may already have been sent. Check the conversation
              before sending it again.
            </AlertDescription>
            <AlertAction>
              <div className="flex flex-wrap gap-2">
                <Button variant="outline" size="sm" onClick={onRetry}>
                  Send again anyway
                </Button>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => setConfirmRetry(false)}
                >
                  Cancel
                </Button>
              </div>
            </AlertAction>
          </Alert>
        )}
      </MessageContent>
    </Message>
  );
}

export function AgentTurn({
  message,
  onSendAgain,
  traceId = message.traceId,
  compactActions = false,
}: {
  message: ChatMessage;
  onSendAgain?: () => void;
  traceId?: string | null;
  compactActions?: boolean;
}) {
  const time = formatTime(message.created_at);

  return (
    <Message tabIndex={compactActions ? 0 : undefined}>
      <MessageContent>
        <TurnRow>
          <Bubble>
            <BubbleContent
              data-agent-answer
              role="article"
              aria-label={`RushDino: ${message.content}`}
            >
              {message.rich_content?.blocks?.length ? (
                message.rich_content.blocks.map((block, index) => {
                  if (block.type === "formatted_text")
                    return block.format === "markdown" ? (
                      <MarkdownContent key={index} content={block.text} />
                    ) : (
                      <p key={index} className="whitespace-pre-wrap">
                        {block.text}
                      </p>
                    );
                  if (block.type === "code_block")
                    return (
                      <CodeBlock
                        key={index}
                        code={block.code}
                        language={block.language ?? undefined}
                      />
                    );
                  if (
                    block.type === "link_list" ||
                    block.type === "link_buttons"
                  )
                    return (
                      <MarkdownContent
                        key={index}
                        content={block.items
                          .map(
                            (item) =>
                              `[${item.label.replaceAll("[", "").replaceAll("]", "")}](${item.url})`,
                          )
                          .join("\n\n")}
                      />
                    );
                  if (block.type === "image")
                    return (
                      <p key={index}>
                        {block.alt ?? "Image"}: {block.url}
                      </p>
                    );
                  return null;
                })
              ) : (
                <MarkdownContent content={message.content} />
              )}
            </BubbleContent>
          </Bubble>
          <MessageFooter compact={compactActions}>
            <CopyButton content={message.content} />
            <MessageTraceButton traceId={traceId} />
            {onSendAgain && !message.id.startsWith("plan-result-") && (
              <Button
                variant="ghost"
                size="icon-xs"
                onClick={onSendAgain}
                aria-label="Send again"
                title="Send again (adds a new turn)"
              >
                <RotateCw />
              </Button>
            )}
            {time && <span>{time}</span>}
          </MessageFooter>
        </TurnRow>
      </MessageContent>
    </Message>
  );
}

/** A bubble with its footer: beside the bubble from 768px, revealed on hover
 * so it adds no height between turns; below it on phones and while a send is
 * pending or failed. */
export function TurnRow({
  align = "start",
  pinned = false,
  children,
}: {
  align?: "start" | "end";
  pinned?: boolean;
  children: ReactNode;
}) {
  return (
    <div
      data-pinned={pinned || undefined}
      className={cn(
        "flex w-full min-w-0 flex-col items-stretch gap-1",
        !pinned && "md:flex-row md:items-end",
        !pinned && align === "end" && "md:flex-row-reverse",
      )}
    >
      {children}
    </div>
  );
}

export function CopyButton({ content }: { content: string }) {
  const [state, copy] = useClipboardCopy(content);
  const label =
    state === "pending"
      ? "Copying to clipboard…"
      : state === "copied"
        ? "Copied to clipboard"
        : state === "failed"
          ? "Could not copy. Please try again."
          : "Copy";

  return (
    <>
      <Button
        type="button"
        variant="ghost"
        size="icon-xs"
        data-copy-state={state}
        disabled={state === "pending"}
        onClick={() => void copy()}
        aria-label={label}
        title={label}
      >
        {state === "pending" ? (
          <Spinner />
        ) : state === "copied" ? (
          <Check size={12} />
        ) : state === "failed" ? (
          <AlertCircle />
        ) : (
          <Copy size={12} />
        )}
      </Button>
      {state !== "idle" ? (
        <span className="t" role="status" aria-live="polite">
          {state === "pending"
            ? "Copying…"
            : state === "copied"
              ? "Copied"
              : "Could not copy; try again."}
        </span>
      ) : null}
    </>
  );
}

function useClipboardCopy(content: string): [CopyState, () => Promise<void>] {
  const [state, setState] = useState<CopyState>("idle");
  const timer = useRef<number | null>(null);
  const attempt = useRef(0);

  useEffect(() => {
    return () => {
      attempt.current += 1;
      if (timer.current !== null) window.clearTimeout(timer.current);
    };
  }, []);

  const copy = async () => {
    if (timer.current !== null) window.clearTimeout(timer.current);
    const copyAttempt = ++attempt.current;
    setState("pending");
    try {
      if (!navigator.clipboard?.writeText)
        throw new Error("Clipboard unavailable");
      await navigator.clipboard.writeText(content);
      if (attempt.current !== copyAttempt) return;
      setState("copied");
      timer.current = window.setTimeout(() => {
        if (attempt.current === copyAttempt) setState("idle");
      }, 1500);
    } catch {
      if (attempt.current !== copyAttempt) return;
      setState("failed");
      timer.current = window.setTimeout(() => {
        if (attempt.current === copyAttempt) setState("idle");
      }, 4000);
    }
  };

  return [state, copy];
}

type CopyState = "idle" | "pending" | "copied" | "failed";

/** Run status is independent of the messages it has already delivered. */
export function ActiveTurn({ traceId }: { traceId?: string | null }) {
  return (
    <Message>
      <MessageContent>
        <TurnRow>
          <Bubble variant="muted">
            <BubbleContent role="status" aria-label="RushDino is working">
              <span className="typing-dots" aria-hidden="true">
                <span />
                <span />
                <span />
              </span>
            </BubbleContent>
          </Bubble>
          {traceId && (
            <MessageFooter>
              <MessageTraceButton traceId={traceId} />
            </MessageFooter>
          )}
        </TurnRow>
      </MessageContent>
    </Message>
  );
}

export function FailureBubble({
  error,
  onSendAgain,
}: {
  error?: string;
  onSendAgain?: () => void;
}) {
  const [open, setOpen] = useState(false);
  const reason = error
    ? shortRunError(error)
    : "Nothing came back for this message.";
  const details = !!error && reason !== error;
  return (
    <Message>
      <MessageContent>
        <div
          role="alert"
          className="flex max-w-full min-w-0 flex-col gap-1 text-sm"
        >
          <div className="flex min-w-0 items-center gap-2">
            <AlertCircle
              className="size-[13px] shrink-0 text-destructive"
              aria-hidden="true"
            />
            <p className="min-w-0 flex-1 truncate" title={reason}>
              <span className="font-medium">Reply stopped</span>
              <span className="text-muted-foreground"> · {reason}</span>
            </p>
            {details && (
              <Button
                variant="ghost"
                size="xs"
                aria-expanded={open}
                onClick={() => setOpen((value) => !value)}
              >
                {open ? "Hide" : "Details"}
              </Button>
            )}
            {onSendAgain && (
              <Button
                variant="ghost"
                size="xs"
                onClick={onSendAgain}
                title="Send again (adds a new turn)"
              >
                <RotateCw data-icon="inline-start" />
                Send again
              </Button>
            )}
          </div>
          {open && (
            <p className="max-h-40 overflow-auto font-mono text-xs break-all whitespace-pre-wrap text-muted-foreground">
              {error}
            </p>
          )}
        </div>
      </MessageContent>
    </Message>
  );
}
