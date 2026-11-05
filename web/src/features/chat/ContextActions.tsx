import type { ReactNode } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import { Spinner } from "@/components/ui/spinner";
import { messageOf } from "@/lib/http";
import { channelKeys } from "../channels/api";
import { chatApi, chatKeys, type Conversation } from "./api";

export function ContextActions({
  conversation,
  usedFraction,
  children,
}: {
  conversation: Conversation;
  usedFraction?: number | null;
  children?: ReactNode;
}) {
  const client = useQueryClient();
  const compact = useMutation({
    mutationFn: () => chatApi.compact(conversation.id),
    onSuccess: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: chatKeys.conversation }),
        client.invalidateQueries({
          queryKey: channelKeys.conversation(conversation.id),
        }),
      ]);
    },
  });
  const compacted = compact.isSuccess && compact.data.status === "compacted";
  const eligible = usedFraction != null && usedFraction > 0.75;
  const busy =
    !!conversation.activeRun || compact.isPending || compacted || !eligible;
  return (
    <div className="mt-3 flex flex-col gap-2">
      <div
        className="grid auto-cols-fr grid-flow-col items-center gap-2"
        aria-label="Context actions"
      >
        {children}
        <Button
          variant="outline"
          size="sm"
          className="flex-1"
          disabled={busy}
          title={
            conversation.activeRun
              ? "Wait for the current run to finish"
              : !eligible
                ? "Available when context usage exceeds 75%"
                : "Summarize older context while keeping your chat history"
          }
          onClick={() => compact.mutate()}
        >
          {compact.isPending && <Spinner data-icon="inline-start" />}
          {compact.isPending
            ? "Compacting…"
            : compacted
              ? "Compacted"
              : "Compact session"}
        </Button>
      </div>
      {compact.isError && (
        <p className="runtime-note" role="alert">
          Could not compact session. {messageOf(compact.error)}
        </p>
      )}
      {compact.isSuccess && !compacted && (
        <p className="runtime-note" role="status">
          No older history to compact.
        </p>
      )}
    </div>
  );
}
