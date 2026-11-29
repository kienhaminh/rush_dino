import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import {
  AlertTriangle,
  CheckCircle2,
  MessagesSquare,
  PauseCircle,
  ShieldAlert,
  Wallet,
} from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ErrorNotice } from "@/components/AsyncContent";
import { Modal } from "@/components/Modal";
import { agentKeys, agentsApi } from "@/features/agents/api";
import { attentionKeys, type AttentionResponse } from "@/lib/attentionApi";

function iconFor(kind: string) {
  switch (kind) {
    case "approval":
    case "question":
      return <ShieldAlert className="size-4 text-attention" />;
    case "pending_channel":
      return <MessagesSquare className="size-4 text-attention" />;
    case "paused_bot":
      return <PauseCircle className="size-4 text-destructive" />;
    case "budget_alert":
    case "budget_skipped_routine":
      return <Wallet className="size-4 text-attention" />;
    default:
      return <AlertTriangle className="size-4 text-attention" />;
  }
}

export function AttentionDialog({
  data,
  isPending,
  error,
  onClose,
  onNavigate,
}: {
  data?: AttentionResponse;
  isPending: boolean;
  error: unknown;
  onClose: () => void;
  onNavigate: () => void;
}) {
  const client = useQueryClient();
  const resumeMutation = useMutation({
    mutationFn: (agentId: string) => agentsApi.resume(agentId),
    onSuccess: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: attentionKeys.all }),
        client.invalidateQueries({ queryKey: agentKeys.all }),
      ]);
    },
  });

  const summary = data?.summary;
  const budget = data?.budget;
  const items = data?.items ?? [];

  return (
    <Modal title="Attention" onClose={onClose}>
      <div className="flex flex-col gap-3">
        <p className="text-sm text-muted-foreground">
          Pending approvals, paused bots, active team blockers, failed routines,
          and spend budget alerts across your workspace.
        </p>

        {summary ? (
          <div className="flex flex-wrap gap-1.5">
            <Badge variant="secondary">{summary.approvals} approvals</Badge>
            <Badge variant="secondary">{summary.paused} paused</Badge>
            <Badge variant="secondary">{summary.blockers} blockers</Badge>
            <Badge variant="secondary">
              {summary.failedRoutines} failed routines
            </Badge>
            <Badge variant="secondary">
              {summary.budgetAlerts} budget alerts
            </Badge>
            {summary.pendingChannels ? (
              <Badge variant="secondary">
                {summary.pendingChannels} new chats
              </Badge>
            ) : null}
          </div>
        ) : null}

        {budget && (budget.dailyLimitUsd || budget.weeklyLimitUsd) ? (
          <div className="rounded-xl bg-item px-4 py-3 text-sm">
            <div className="flex items-center justify-between font-medium">
              <span>Spend caps</span>
              <Link
                to="/settings"
                className="text-muted-foreground underline underline-offset-2 hover:text-foreground"
                onClick={() => {
                  onNavigate();
                  onClose();
                }}
              >
                Adjust in Settings
              </Link>
            </div>
            <div className="mt-1 flex flex-wrap gap-3 text-muted-foreground">
              {budget.dailyLimitUsd ? (
                <span>
                  Daily: ${budget.dailySpentUsd.toFixed(2)} / $
                  {budget.dailyLimitUsd.toFixed(2)}
                </span>
              ) : null}
              {budget.weeklyLimitUsd ? (
                <span>
                  Weekly: ${budget.weeklySpentUsd.toFixed(2)} / $
                  {budget.weeklyLimitUsd.toFixed(2)}
                </span>
              ) : null}
            </div>
          </div>
        ) : null}

        <ErrorNotice error={error ?? resumeMutation.error} />

        {isPending && !data ? (
          <p className="text-sm text-muted-foreground">Loading inbox…</p>
        ) : items.length === 0 ? (
          <div className="flex items-center gap-2 rounded-xl bg-item px-4 py-3 text-sm text-muted-foreground">
            <CheckCircle2 className="size-4 text-icon" />
            <span>Nothing needs your decision.</span>
          </div>
        ) : (
          <ul className="flex flex-col rounded-xl bg-item p-1">
            {items.map((item) => (
              <li
                key={item.id}
                className="flex flex-col gap-1 rounded-lg px-3 py-2 text-sm"
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="flex min-w-0 items-center gap-1.5 font-medium">
                    {iconFor(item.kind)}
                    <span className="truncate">{item.title}</span>
                  </div>
                  <Badge
                    variant={
                      item.severity === "high" ? "destructive" : "outline"
                    }
                  >
                    {item.kind.replace(/_/g, " ")}
                  </Badge>
                </div>
                <p className="whitespace-pre-wrap text-muted-foreground">
                  {item.detail}
                </p>
                <div className="flex flex-wrap items-center gap-2 pt-0.5">
                  {item.kind === "paused_bot" && item.agentId ? (
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      disabled={resumeMutation.isPending}
                      onClick={() => resumeMutation.mutate(item.agentId!)}
                    >
                      {resumeMutation.isPending ? "Resuming…" : "Resume bot"}
                    </Button>
                  ) : null}
                  {item.conversationId ? (
                    <Link
                      to={
                        item.conversationId === "desktop"
                          ? "/chat"
                          : `/sessions/${encodeURIComponent(item.conversationId)}`
                      }
                      className="text-muted-foreground underline underline-offset-2 hover:text-foreground"
                      onClick={() => {
                        onNavigate();
                        onClose();
                      }}
                    >
                      Open conversation
                    </Link>
                  ) : item.agentId ? (
                    <Link
                      to={
                        item.agentId === "main"
                          ? "/chat"
                          : `/chat/${encodeURIComponent(item.agentId)}`
                      }
                      className="text-muted-foreground underline underline-offset-2 hover:text-foreground"
                      onClick={() => {
                        onNavigate();
                        onClose();
                      }}
                    >
                      Open {item.agentId}
                    </Link>
                  ) : item.kind === "pending_channel" ? (
                    <Link
                      to="/channels"
                      className="text-muted-foreground underline underline-offset-2 hover:text-foreground"
                      onClick={() => {
                        onNavigate();
                        onClose();
                      }}
                    >
                      Review in Channels
                    </Link>
                  ) : item.kind === "budget_alert" ? (
                    <Link
                      to="/settings"
                      className="text-muted-foreground underline underline-offset-2 hover:text-foreground"
                      onClick={() => {
                        onNavigate();
                        onClose();
                      }}
                    >
                      Open Settings
                    </Link>
                  ) : null}
                </div>
              </li>
            ))}
          </ul>
        )}
      </div>
    </Modal>
  );
}
