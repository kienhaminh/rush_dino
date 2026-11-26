import {
  Card,
  CardHeader,
  CardTitle,
  CardDescription,
  CardContent,
} from "@/components/ui/card";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { messageOf } from "@/lib/http";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { HelpCircle } from "lucide-react";
import { AgentForm } from "./AgentForm";
import { chatApi, chatKeys } from "./api";
import type { InputRequest } from "./api";

export function QuestionForm({
  request,
  conversationKey = chatKeys.conversation,
}: {
  request: InputRequest;
  /** The query to refresh once answered; defaults to Main's conversation. */
  conversationKey?: readonly unknown[];
}) {
  const client = useQueryClient();
  const mutation = useMutation({
    mutationFn: (values?: Record<string, unknown>) =>
      chatApi.answer(
        request.requestId,
        values,
        values?.decision === "allow"
          ? request.payload.approval?.command
          : undefined,
      ),
    onSuccess: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: conversationKey }),
        client.invalidateQueries({ queryKey: ["input-requests"] }),
        client.invalidateQueries({ queryKey: ["agents"] }),
      ]);
    },
  });
  return (
    <QuestionCard
      request={request}
      pending={mutation.isPending}
      error={mutation.error}
      onSubmit={(values) => mutation.mutate(values)}
      onCancel={() => mutation.mutate(undefined)}
    />
  );
}

/** A question from an agent, shown as a form card in the conversation. */
export function QuestionCard({
  request,
  pending,
  error,
  onSubmit,
  onCancel,
}: {
  request: InputRequest;
  pending: boolean;
  error: unknown;
  onSubmit: (values: Record<string, unknown>) => void;
  onCancel: () => void;
}) {
  const { spec, approval } = request.payload;
  const actionUnavailable =
    approval && (!approval.command.trim() || !approval.cwd.trim());
  if (approval)
    return (
      <div className="w-4/5 max-w-[540px] min-w-0 max-md:w-full">
        <Card>
          <CardHeader>
            <Badge variant="attention">
              <HelpCircle data-icon="inline-start" />
              Approval needed
            </Badge>
            <CardTitle>{spec.title}</CardTitle>
            {approval.summary && (
              <CardDescription className="whitespace-pre-wrap break-words">
                {approval.summary}
              </CardDescription>
            )}
          </CardHeader>
          <CardContent className="min-w-0">
            <div className="flex min-w-0 flex-col gap-3">
              <div className="min-w-0 text-sm">
                <p className="font-medium">Working directory</p>
                <p className="whitespace-pre-wrap [overflow-wrap:anywhere]">
                  {approval.cwd}
                </p>
              </div>
              <div className="min-w-0 text-sm">
                <p className="font-medium">Command</p>
                <pre className="min-w-0 whitespace-pre-wrap rounded-md bg-muted p-3 text-xs [overflow-wrap:anywhere]">
                  {approval.command}
                </pre>
              </div>
              {!!error && (
                <p role="alert" className="text-sm text-destructive">
                  {messageOf(error)}
                </p>
              )}
              {actionUnavailable && (
                <p role="alert" className="text-sm text-destructive">
                  Action details are unavailable. Deny this request.
                </p>
              )}
              <div className="flex gap-2">
                <Button
                  disabled={pending || actionUnavailable}
                  onClick={() => onSubmit({ decision: "allow" })}
                >
                  Allow
                </Button>
                <Button variant="outline" disabled={pending} onClick={onCancel}>
                  Deny
                </Button>
              </div>
            </div>
          </CardContent>
        </Card>
      </div>
    );
  if ((spec.version ?? 1) !== 1)
    return (
      <p role="alert" className="text-sm text-muted-foreground">
        This form version is unsupported. Update the app to answer it.
      </p>
    );
  return (
    <div className="w-4/5 max-w-[540px] max-md:w-full">
      <Card>
        <CardHeader>
          <Badge variant="attention">
            <HelpCircle data-icon="inline-start" />
            Question
          </Badge>
          <CardTitle>{spec.title}</CardTitle>
          {spec.description && (
            <CardDescription>{spec.description}</CardDescription>
          )}
        </CardHeader>
        <CardContent>
          <AgentForm
            key={request.requestId}
            spec={spec}
            prefix={request.requestId}
            pending={pending}
            error={error}
            onSubmit={onSubmit}
            onCancel={onCancel}
          />
        </CardContent>
      </Card>
    </div>
  );
}
