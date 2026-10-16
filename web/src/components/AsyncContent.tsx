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
  if (pending)
    return (
      <Empty role="status">
        <EmptyHeader>
          <EmptyMedia variant="icon">
            <Spinner />
          </EmptyMedia>
          <EmptyTitle>{pendingTitle}</EmptyTitle>
        </EmptyHeader>
      </Empty>
    );
  if (error)
    return (
      <Empty role="alert">
        <EmptyHeader>
          <EmptyMedia variant="icon">
            <AlertCircle />
          </EmptyMedia>
          <EmptyTitle>{errorTitle}</EmptyTitle>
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
    <Empty>
      <EmptyHeader>
        <EmptyMedia>
          <img className="size-12" src="/app-icon.png" alt="" />
        </EmptyMedia>
        <EmptyTitle>{title}</EmptyTitle>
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
