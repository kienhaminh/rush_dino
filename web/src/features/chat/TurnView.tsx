import { useEffect, useRef, useState } from "react";
import { AlertCircle, Check, Copy, Edit2, RotateCw } from "lucide-react";
import { MessageTraceButton } from "./MessageTrace";
import { MarkdownContent } from "./MarkdownContent";
import type { Message as ChatMessage } from "./api";
import {
  Message,
  MessageContent,
  MessageFooter,
} from "@/components/ui/message";
import { Bubble, BubbleContent } from "@/components/ui/bubble";
import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { Alert, AlertTitle, AlertDescription } from "@/components/ui/alert";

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
  onEdit,
}: {
  message: ChatMessage;
  onEdit?: (content: string) => void;
}) {
  const time = formatTime(message.created_at);

  return (
    <Message align="end">
      <MessageContent>
        <Bubble variant="tinted" align="end">
          <BubbleContent
            role="article"
            aria-label={`You: ${message.content}`}
            className="whitespace-pre-wrap"
          >
            {message.content}
          </BubbleContent>
        </Bubble>
        <MessageFooter>
          {time && <span>{time}</span>}
          <CopyButton content={message.content} />
          <MessageTraceButton traceId={message.traceId} />
          {onEdit && (
            <Button
              variant="ghost"
              size="icon-xs"
              onClick={() => onEdit(message.content)}
              aria-label="Edit"
              title="Edit"
            >
              <Edit2 />
            </Button>
          )}
        </MessageFooter>
      </MessageContent>
    </Message>
  );
}

export function AgentTurn({
  message,
  onRetry,
}: {
  message: ChatMessage;
  onRetry?: () => void;
}) {
  const time = formatTime(message.created_at);

  return (
    <Message>
      <MessageContent>
        <Bubble variant="muted">
          <BubbleContent
            role="article"
            aria-label={`RushDino: ${message.content}`}
          >
            <MarkdownContent content={message.content} />
          </BubbleContent>
        </Bubble>
        <MessageFooter>
          <CopyButton content={message.content} />
          <MessageTraceButton traceId={message.traceId} />
          {onRetry && (
            <Button
              variant="ghost"
              size="icon-xs"
              onClick={onRetry}
              aria-label="Retry"
              title="Retry"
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

function CopyButton({ content }: { content: string }) {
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
          <Check size={13} />
        ) : state === "failed" ? (
          <AlertCircle />
        ) : (
          <Copy size={13} />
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

export function WorkingBubble({ since }: { since?: number }) {
  const [startTime] = useState(() => since ?? Date.now());
  const [elapsed, setElapsed] = useState("0.0s");

  useEffect(() => {
    const interval = setInterval(() => {
      const sec = Math.max((Date.now() - startTime) / 1000, 0);
      setElapsed(
        sec < 60
          ? `${sec.toFixed(1)}s`
          : `${Math.floor(sec / 60)}m ${Math.floor(sec % 60)}s`,
      );
    }, 100);
    return () => clearInterval(interval);
  }, [startTime]);

  return (
    <Message>
      <MessageContent>
        <Bubble variant="muted" className="working-bubble">
          <BubbleContent
            role="status"
            aria-label="RushDino is working"
            className="flex items-center gap-3"
          >
            <Spinner />
            <span>Thinking…</span>
            <span>{elapsed}</span>
          </BubbleContent>
        </Bubble>
      </MessageContent>
    </Message>
  );
}

export function FailureBubble({
  error,
  onRetry,
}: {
  error?: string;
  onRetry?: () => void;
}) {
  return (
    <Alert variant="destructive">
      <AlertCircle />
      <AlertTitle>The reply stopped</AlertTitle>
      <AlertDescription>
        {error ||
          "Nothing came back for this message, and RushDino will not retry on its own."}
        {onRetry && (
          <Button variant="outline" size="sm" onClick={onRetry}>
            <RotateCw data-icon="inline-start" />
            Retry
          </Button>
        )}
      </AlertDescription>
    </Alert>
  );
}
