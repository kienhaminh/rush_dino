import { useState } from "react";
import {
  AlertCircle,
  Copy,
  Hash,
  MoreHorizontal,
  RotateCw,
} from "lucide-react";
import { QuietIcon } from "@/components/QuietIcon";
import { useDeveloperMode } from "@/lib/developerMode";
import { MessageTrace, MessageTraceButton } from "@/components/conversation/MessageTrace";
import { shortRunError } from "../state/runError";
import { CodeBlock } from "@/components/conversation/CodeBlock";
import { MarkdownContent } from "@/components/conversation/MarkdownContent";
import type { Message as ChatMessage } from "../api";
import {
  Message,
  MessageContent,
  MessageFooter,
} from "@/components/ui/message";
import { Bubble, BubbleContent } from "@/components/ui/bubble";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Alert, AlertAction, AlertDescription } from "@/components/ui/alert";

async function copyText(text: string): Promise<void> {
  try {
    await navigator.clipboard?.writeText(text);
  } catch {
    /* Ignore clipboard unavailability in restricted browser contexts. */
  }
}

export function MessageActionMenu({
  content,
  messageId,
  align,
  traceId,
}: {
  content: string;
  messageId: string;
  align: "start" | "end";
  traceId?: string | null;
}) {
  const [open, setOpen] = useState(false);
  const [traceOpen, setTraceOpen] = useState(false);
  const developerMode = useDeveloperMode();

  return (
    <>
      {/* Revealed on hover or focus from 768px, like a message footer. */}
      <span
        data-open={open || undefined}
        className="shrink-0 opacity-0 transition-opacity duration-150 group-hover/message:opacity-100 group-focus-within/message:opacity-100 data-[open]:opacity-100 max-md:opacity-100"
      >
        <DropdownMenu open={open} onOpenChange={setOpen}>
          <DropdownMenuTrigger
            render={
              <Button
                type="button"
                variant="ghost"
                size="icon-xs"
                aria-label="Message actions"
              />
            }
          >
            <MoreHorizontal className="size-3.5" aria-hidden="true" />
          </DropdownMenuTrigger>
          <DropdownMenuContent
            align={align === "end" ? "end" : "start"}
            className="min-w-36"
          >
            <DropdownMenuItem onClick={() => void copyText(content)}>
              <Copy className="size-3.5" aria-hidden="true" />
              Copy
            </DropdownMenuItem>
            <DropdownMenuItem onClick={() => void copyText(messageId)}>
              <Hash className="size-3.5" aria-hidden="true" />
              Copy ID
            </DropdownMenuItem>
            {developerMode && traceId ? (
              <DropdownMenuItem
                aria-label="View message trace"
                onClick={() => setTraceOpen(true)}
              >
                <QuietIcon name="trace" size={12} />
                View trace
              </DropdownMenuItem>
            ) : null}
          </DropdownMenuContent>
        </DropdownMenu>
      </span>
      {traceOpen && traceId ? (
        <MessageTrace traceId={traceId} onClose={() => setTraceOpen(false)} />
      ) : null}
    </>
  );
}

export function UserTurn({
  message,
  authorLabel = "You",
  sending,
  error,
  onRetry,
  onDismiss,
  unconfirmed = false,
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
  const failed = error !== undefined;
  const [confirmRetry, setConfirmRetry] = useState(false);

  return (
    <Message align="end">
      <MessageContent>
        <div className="flex w-full max-w-full min-w-0 items-center justify-end gap-1.5">
          <MessageActionMenu
            content={message.content}
            messageId={message.id}
            align="end"
            traceId={message.traceId}
          />
          <Bubble variant="tinted" align="end">
            <BubbleContent
              role="article"
              aria-label={`${authorLabel}: ${message.content}`}
              className="whitespace-pre-wrap"
            >
              {message.content}
            </BubbleContent>
          </Bubble>
        </div>
        {/* A message still sending, or not sent, keeps its footer in view. */}
        {(sending || failed) && (
          <MessageFooter data-pinned>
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
          </MessageFooter>
        )}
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
  traceId = message.traceId,
}: {
  message: ChatMessage;
  onSendAgain?: () => void;
  traceId?: string | null;
  compactActions?: boolean;
}) {
  return (
    <Message>
      <MessageContent>
        <div className="flex max-w-full min-w-0 items-center gap-1.5">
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
          <MessageActionMenu
            content={message.content}
            messageId={message.id}
            align="start"
            traceId={traceId}
          />
        </div>
      </MessageContent>
    </Message>
  );
}

/** Run status is independent of the messages it has already delivered. */
export function ActiveTurn({ traceId }: { traceId?: string | null }) {
  return (
    <Message>
      <MessageContent>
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
