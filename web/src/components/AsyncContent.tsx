import type { ReactNode } from "react";
import { AlertCircle } from "lucide-react";
import { messageOf } from "../lib/http";
import { Button } from "@/components/ui/button";
import { Alert, AlertTitle, AlertDescription } from "@/components/ui/alert";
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
            <Skeleton className="size-9 rounded-lg" />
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
  if (error)
    return (
      <Empty role="alert" className="content-state">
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
          <EmptyDescription>{messageOf(error)}</EmptyDescription>
        </EmptyHeader>
        <EmptyContent>
          <Button onClick={retry}>Try again</Button>
        </EmptyContent>
      </Empty>
    );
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
    <Empty className="content-state">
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
    <Alert variant="destructive">
      <AlertCircle />
      <AlertTitle>Something went wrong</AlertTitle>
      <AlertDescription>{messageOf(error)}</AlertDescription>
    </Alert>
  ) : null;
}
