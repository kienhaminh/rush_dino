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
import { chatApi, chatKeys } from "@/features/chat/api";
import type { InputRequest } from "@/features/chat/api";
import { AgentForm } from "./AgentForm";
import "./QuestionForm.css";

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
        values?.decision === "allow" || values?.decision === "allow_session"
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
      <section
        className="approval-gate w-4/5 max-w-[540px] min-w-0 max-md:w-full"
        aria-label={spec.title}
      >
        <p className="approval-gate-eyebrow">
          <HelpCircle aria-hidden="true" />
          Approval needed
        </p>
        <h3 className="approval-gate-title">{spec.title}</h3>
        {approval.summary && (
          <p className="approval-gate-summary">{approval.summary}</p>
        )}
        <div className="approval-gate-field">
          <p>Working directory</p>
          <code>{approval.cwd}</code>
        </div>
        <div className="approval-gate-field">
          <p>Command</p>
          <pre>{approval.command}</pre>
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
        <div className="flex flex-wrap gap-2">
          <Button
            disabled={pending || actionUnavailable}
            onClick={() => onSubmit({ decision: "allow" })}
          >
            Allow
          </Button>
          <Button
            variant="secondary"
            disabled={pending || actionUnavailable}
            onClick={() => onSubmit({ decision: "allow_session" })}
          >
            Allow for this session
          </Button>
          <Button variant="outline" disabled={pending} onClick={onCancel}>
            Deny
          </Button>
        </div>
      </section>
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
