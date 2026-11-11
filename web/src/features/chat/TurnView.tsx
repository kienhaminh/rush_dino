import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import { AlertCircle, Check, Copy, RotateCw } from "lucide-react";
import { MessageTraceButton, type Trace } from "./MessageTrace";
import { ThinkingTrace } from "./ThinkingTrace";
import type { TurnNote } from "./turnLayout";
import { useTurnTrace } from "./useTurnTrace";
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
import { PanelHost } from "../intelligent-ui/PanelHost";
import { panelExplanation } from "../intelligent-ui/types";
import { InlineUi, InlineUiMessage } from "../inline-ui/InlineUi";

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
}) {
  const time = formatTime(message.created_at);
  const failed = error !== undefined;
  const [confirmRetry, setConfirmRetry] = useState(false);

  return (
    <Message align="end">
      <MessageContent>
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
        <MessageFooter data-pinned={sending || failed || undefined}>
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
              onClick={() => (unconfirmed ? setConfirmRetry(true) : onRetry())}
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

function readableWorkflowNotice(message: ChatMessage): string | null {
  if (!message.id.startsWith("plan-result-")) return null;
  const match = message.content.match(
    /^\[Workflow: ([\s\S]*?)\]\(rushdino:\/\/workflows\/([a-zA-Z0-9_-]+)\)\nStatus: ([a-z_]+) — [^\n]*(?:\n\n([\s\S]*))?$/,
  );
  if (!match) return null;
  const [, title, id, state, summary] = match;
  if (!title || !id || !state) return null;
  const labels: Record<string, string> = {
    completed: "The Workflow completed.",
    failed:
      "The Workflow did not complete. Open it to review the report and what needs attention.",
    cancelled:
      "The Workflow was cancelled. Results from earlier steps remain available.",
    unknown:
      "The result could not be confirmed. Check the recorded attempts before running it again.",
    waiting_for_input:
      "The Workflow is paused. Open it to see what is needed to continue.",
  };
  if (!labels[state]) return null;
  const cleanTitle = title
    .replace(/[[\]\\`*_<>]/g, "")
    .replace(/\s+/g, " ")
    .trim();
  const characters = Array.from(cleanTitle);
  const shortTitle =
    characters.length > 60
      ? `${characters
          .slice(0, 57)
          .join("")
          .replace(/\s+\S*$/, "")}…`
      : cleanTitle;
  return `[${shortTitle || "View workflow"}](rushdino://workflows/${id})\n\n${labels[state]}${summary ? `\n\n${summary}` : ""}`;
}

export function AgentTurn({
  message,
  onSendAgain,
  trace,
  notes,
}: {
  message: ChatMessage;
  onSendAgain?: () => void;
  /** The turn's trace; its steps fold into a "Worked for" header above the answer. */
  trace?: Trace;
  /** What Dino said before its tool calls; it reads among the steps. */
  notes?: TurnNote[];
}) {
  const time = formatTime(message.created_at);
  const workflowNotice = readableWorkflowNotice(message);
  const uiBlocks = useMemo(
    () =>
      (message.rich_content?.blocks ?? []).flatMap((block) =>
        block.type === "ui" ? [block.ui] : [],
      ),
    [message.rich_content],
  );

  return (
    <Message>
      <MessageContent>
        {trace?.root && (
          <ThinkingTrace
            trace={trace}
            className="open"
            thoughts={false}
            notes={notes}
          />
        )}
        <div
          data-agent-answer
          role="article"
          aria-label={`RushDino: ${workflowNotice ?? message.content}`}
        >
          {workflowNotice ? (
            <MarkdownContent content={workflowNotice} />
          ) : message.rich_content?.blocks?.length ? (
            <InlineUiMessage blocks={uiBlocks}>
              {message.rich_content.blocks.map((block, index) => {
                if (block.type === "ui")
                  return <InlineUi key={index} block={block.ui} />;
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
                if (block.type === "link_list" || block.type === "link_buttons")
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
                if (block.type === "openui") {
                  const blocks = message.rich_content?.blocks ?? [];
                  const explanation = blocks.some(
                    (candidate) => candidate.type === "formatted_text",
                  )
                    ? ""
                    : panelExplanation(
                        message.rich_content?.fallbackText || message.content,
                        block.panel,
                      );
                  return (
                    <Fragment key={index}>
                      {explanation && (
                        <p className="whitespace-pre-wrap">{explanation}</p>
                      )}
                      <PanelHost panel={block.panel} messageId={message.id} />
                    </Fragment>
                  );
                }
                return null;
              })}
            </InlineUiMessage>
          ) : (
            <MarkdownContent content={message.content} />
          )}
        </div>
        <MessageFooter>
          <CopyButton content={workflowNotice ?? message.content} />
          <MessageTraceButton traceId={message.traceId} />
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
      </MessageContent>
    </Message>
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

/** True once the element has scrolled into view, so older turns load lazily. */
function useSeen<T extends Element>() {
  const [node, setNode] = useState<T | null>(null);
  const [seen, setSeen] = useState(typeof IntersectionObserver === "undefined");
  useEffect(() => {
    if (seen || !node) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) setSeen(true);
      },
      // The chat scrolls inside its own viewport, which clips turns the page margin would miss.
      {
        root: node.closest('[data-slot="scroll-area-viewport"]'),
        rootMargin: "400px 0px",
      },
    );
    observer.observe(node);
    return () => observer.disconnect();
  }, [node, seen]);
  return [setNode, seen] as const;
}

/** An answer in the chat with its trace, loaded once the turn is near view. */
export function TracedAgentTurn({
  message,
  traceId,
  notes,
  onSendAgain,
}: {
  message: ChatMessage;
  /** The trace whose steps head this answer; null when another answer shows them. */
  traceId: string | null;
  notes?: TurnNote[];
  onSendAgain?: () => void;
}) {
  const [ref, seen] = useSeen<HTMLDivElement>();
  const trace = useTurnTrace(traceId, { enabled: seen });
  return (
    <div ref={ref}>
      <AgentTurn
        message={message}
        onSendAgain={onSendAgain}
        trace={trace}
        notes={notes}
      />
    </div>
  );
}

/** The run in flight: its live steps, or typing dots until the trace starts. */
export function ActiveTurn({
  trace,
  notes,
}: {
  trace: Trace | undefined;
  notes?: TurnNote[];
}) {
  if (!trace?.root) return <WorkingBubble />;
  return (
    <Message>
      <MessageContent>
        <ThinkingTrace
          trace={trace}
          className="open"
          thoughts={false}
          notes={notes}
        />
      </MessageContent>
    </Message>
  );
}

/** Three pulsing dots, like a contact typing, while RushDino works. */
export function WorkingBubble() {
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
