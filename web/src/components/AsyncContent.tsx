import { useState, type ReactNode } from "react";
import { AlertCircle, Check, Copy, KeyRound } from "lucide-react";
import { messageOf } from "../lib/http";
import { Button } from "@/components/ui/button";
import { Alert, AlertDescription } from "@/components/ui/alert";
import {
  Empty,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
  EmptyDescription,
  EmptyContent,
} from "@/components/ui/empty";
import { Spinner } from "@/components/ui/spinner";
import { Skeleton } from "@/components/ui/skeleton";

export function ContentLoading({
  label = "Loading workspace…",
}: {
  label?: string;
}) {
  return (
    <div className="content-loading" role="status" aria-label={label}>
      <div className="content-loading-label">
        <Spinner />
        {label}
      </div>
      <div className="content-loading-rows" aria-hidden="true">
        {[0, 1, 2].map((row) => (
          <div className="content-loading-row" key={row}>
            <Skeleton className="size-9" />
            <div className="flex min-w-0 flex-1 flex-col gap-2">
              <Skeleton className="h-3 w-2/5" />
              <Skeleton className="h-3 w-3/4" />
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}

function LaunchLinkRequired({ retry }: { retry: () => unknown }) {
  const [copied, setCopied] = useState(false);
  const origin =
    typeof window !== "undefined" ? window.location.origin : "http://127.0.0.1";
  const command = `rushdino open --url ${origin}`;
  const copyCommand = async () => {
    try {
      await navigator.clipboard.writeText(command);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2000);
    } catch {
      /* Clipboard can be unavailable in restricted contexts. */
    }
  };
  return (
    <Empty role="alert" size="lg">
      <EmptyHeader>
        <EmptyMedia variant="icon">
          <KeyRound />
        </EmptyMedia>
        <EmptyTitle>
          <h2>Open with a launch link</h2>
        </EmptyTitle>
        <EmptyDescription>
          Each browser signs in once with a one-time launch link. Run this command
          to open an authorized session:
        </EmptyDescription>
        <EmptyDescription>
          <code className="inline-block rounded-md bg-muted px-2.5 py-1.5 font-mono text-xs text-foreground">
            {command}
          </code>
        </EmptyDescription>
      </EmptyHeader>
      <EmptyContent className="flex flex-row flex-wrap items-center justify-center">
        <div className="flex flex-row flex-wrap items-center justify-center gap-2">
          <Button onClick={copyCommand}>
            {copied ? (
              <Check data-icon="inline-start" />
            ) : (
              <Copy data-icon="inline-start" />
            )}
            {copied ? "Copied" : "Copy command"}
          </Button>
          <Button variant="outline" onClick={retry}>
            Try again
          </Button>
        </div>
      </EmptyContent>
    </Empty>
  );
}

export function AsyncContent({
  pending,
  error,
  retry,
  children,
  pendingTitle = "Loading workspace…",
  errorTitle = "Unable to load workspace",
}: {
  pending: boolean;
  error: unknown;
  retry: () => unknown;
  children: ReactNode;
  pendingTitle?: string;
  errorTitle?: string;
}) {
  if (pending) return <ContentLoading label={pendingTitle} />;
  if (error) {
    const detail = messageOf(error);
    if (detail.includes("No browser session")) {
      return <LaunchLinkRequired retry={retry} />;
    }
    return (
      <Empty role="alert" size="lg">
        <EmptyHeader>
          <EmptyMedia variant="icon">
            <AlertCircle />
          </EmptyMedia>
          <EmptyTitle>
            <h2>{errorTitle}</h2>
          </EmptyTitle>
          <EmptyDescription>
            Check your local server connection and try again.
          </EmptyDescription>
          <EmptyDescription>{detail}</EmptyDescription>
        </EmptyHeader>
        <EmptyContent>
          <Button onClick={retry}>Try again</Button>
        </EmptyContent>
      </Empty>
    );
  }
  return children;
}
export function EmptyState({
  title,
  description,
  children,
}: {
  title: string;
  description: string;
  children?: ReactNode;
}) {
  return (
    <Empty size="lg">
      <EmptyHeader>
        <EmptyMedia>
          <img className="size-12" src="/app-icon.png" alt="" />
        </EmptyMedia>
        <EmptyTitle>
          <h2>{title}</h2>
        </EmptyTitle>
        <EmptyDescription>{description}</EmptyDescription>
      </EmptyHeader>
      {children && <EmptyContent>{children}</EmptyContent>}
    </Empty>
  );
}
export function ErrorNotice({ error }: { error: unknown }) {
  return error ? (
    <Alert appearance="inline" variant="destructive">
      <AlertCircle />
      <AlertDescription>{messageOf(error)}</AlertDescription>
    </Alert>
  ) : null;
}
