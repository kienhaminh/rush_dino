import { useEffect, useRef, useState } from "react";
import { AlertCircle, Check, Copy, LoaderCircle } from "lucide-react";
import { Button } from "@/components/ui/button";

export function CodeBlock({
  language,
  code,
}: {
  language?: string;
  code: string;
}) {
  const [copyState, setCopyState] = useState<CopyState>("idle");
  const timer = useRef<number | null>(null);
  const attempt = useRef(0);

  useEffect(() => {
    return () => {
      attempt.current += 1;
      if (timer.current !== null) window.clearTimeout(timer.current);
    };
  }, []);

  const handleCopy = async () => {
    if (timer.current !== null) window.clearTimeout(timer.current);
    const copyAttempt = ++attempt.current;
    setCopyState("pending");
    try {
      if (!navigator.clipboard?.writeText)
        throw new Error("Clipboard unavailable");
      await navigator.clipboard.writeText(code);
      if (attempt.current !== copyAttempt) return;
      setCopyState("copied");
      timer.current = window.setTimeout(() => {
        if (attempt.current === copyAttempt) setCopyState("idle");
      }, 1500);
    } catch {
      if (attempt.current !== copyAttempt) return;
      setCopyState("failed");
      timer.current = window.setTimeout(() => {
        if (attempt.current === copyAttempt) setCopyState("idle");
      }, 4000);
    }
  };
  const label =
    copyState === "pending"
      ? "Copying code…"
      : copyState === "copied"
        ? "Copied to clipboard"
        : copyState === "failed"
          ? "Could not copy code. Please try again."
          : "Copy code";

  return (
    <div className="md-code-block">
      <div className="md-code-lang">
        <span>{language ?? "Code"}</span>
        <Button
          variant="ghost"
          size="icon-sm"
          type="button"
          className="ml-auto"
          data-copy-state={copyState}
          disabled={copyState === "pending"}
          onClick={() => void handleCopy()}
          aria-label={label}
          title={label}
        >
          {copyState === "pending" ? (
            <LoaderCircle size={12} className="spin" />
          ) : copyState === "copied" ? (
            <Check size={12} />
          ) : copyState === "failed" ? (
            <AlertCircle size={12} className="text-destructive" />
          ) : (
            <Copy size={12} />
          )}
        </Button>
        {copyState !== "idle" ? (
          <span
            className="md-copy-feedback"
            role="status"
            aria-live="polite"
            data-copy-state={copyState}
          >
            {copyState === "pending"
              ? "Copying…"
              : copyState === "copied"
                ? "Copied"
                : "Could not copy; try again."}
          </span>
        ) : null}
      </div>
      <pre>
        <code>{code}</code>
      </pre>
    </div>
  );
}

type CopyState = "idle" | "pending" | "copied" | "failed";
