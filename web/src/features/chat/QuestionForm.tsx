import {
  Card,
  CardHeader,
  CardTitle,
  CardDescription,
  CardContent,
} from "@/components/ui/card";
import { Badge } from "@/components/ui/badge";
import { Alert, AlertDescription } from "@/components/ui/alert";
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
      chatApi.answer(request.requestId, values),
    onSuccess: () => client.invalidateQueries({ queryKey: conversationKey }),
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
  const { spec } = request.payload;
  if ((spec.version ?? 1) !== 1)
    return (
      <Alert>
        <AlertDescription>
          This form version is unsupported. Update the app to answer it.
        </AlertDescription>
      </Alert>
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
