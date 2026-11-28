import { useMutation, useQueryClient } from "@tanstack/react-query";
import { AlertCircle } from "lucide-react";
import { ErrorNotice } from "@/components/AsyncContent";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { AgentAvatar, LottieAvatar } from "@/features/agents/AgentAvatar";
import { AgentMoodBadge } from "@/features/agents/AgentMoodBadge";
import { agentKeys, agentsApi, type Agent } from "@/features/agents/api";
import { attentionKeys } from "@/lib/attentionApi";
import mascotAnimation from "../../../../../assets/mascot/head.lottie.json";

export function BotProfilePanel({
  agent,
  name,
  isDino,
}: {
  agent?: Agent;
  name: string;
  isDino: boolean;
}) {
  const client = useQueryClient();
  const resume = useMutation({
    mutationFn: (id: string) => agentsApi.resume(id),
    onSuccess: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: agentKeys.all }),
        client.invalidateQueries({ queryKey: agentKeys.main }),
        client.invalidateQueries({ queryKey: attentionKeys.all }),
      ]);
    },
  });

  return (
    <section
      className="flex flex-col items-center gap-1 pt-6 pb-1 text-center"
      aria-label={`${name} profile`}
    >
      {isDino ? (
        <LottieAvatar data={mascotAnimation} size={56} framed={false} />
      ) : (
        <AgentAvatar
          id={agent?.id ?? name}
          name={name}
          avatar={agent?.avatar}
          mood={agent?.mood}
          pendingApprovalCount={agent?.pendingApprovalCount}
          lastCompletedAt={agent?.lastCompletedAt}
          size={56}
        />
      )}
      <h2 className="text-lg font-medium break-words">{name}</h2>
      {!isDino && agent && (
        <div className="flex flex-wrap items-center justify-center gap-1.5">
          <AgentMoodBadge mood={agent.mood} title={agent.activeTask} />
          {agent.spaceOwner && (
            <Badge variant="outline">Space: {agent.spaceOwner}</Badge>
          )}
        </div>
      )}
      {agent?.pausedReason && (
        <Alert
          variant="default"
          appearance="boxed"
          className="w-full text-left"
        >
          <AlertCircle />
          <AlertDescription>
            <div className="flex flex-col items-start gap-2">
              <span>Paused: {agent.pausedReason}</span>
              <ErrorNotice error={resume.error} />
              <Button
                size="sm"
                variant="outline"
                disabled={resume.isPending}
                onClick={() => resume.mutate(agent.id)}
              >
                {resume.isPending ? "Resuming…" : "Resume bot"}
              </Button>
            </div>
          </AlertDescription>
        </Alert>
      )}
    </section>
  );
}
