import { QueryClientContext, useQuery } from "@tanstack/react-query";
import { useContext } from "react";
import {
  type AgentActivity,
  type AgentMood,
  type AgentOutcome,
  agentKeys,
  agentsApi,
} from "./api";
import type { BotAvatarSpec } from "./botAvatarData";
import { BotAvatar } from "./BotAvatar";

type AgentAvatarProps = {
  id: string;
  name?: string;
  avatar?: BotAvatarSpec | null;
  mood?: AgentMood;
  activity?: AgentActivity | null;
  pendingApprovalCount?: number;
  lastOutcome?: AgentOutcome | null;
  lastOutcomeAt?: string | null;
  size?: number;
};

/** A bot's face showing its live state, activity and latest result. Values
 * the caller passes win; the rest come from the agents list when a query
 * client is present. */
export function AgentAvatar(props: AgentAvatarProps) {
  const client = useContext(QueryClientContext);
  return client ? (
    <LiveAgentAvatar {...props} />
  ) : (
    <StaticAgentAvatar {...props} />
  );
}

function LiveAgentAvatar(props: AgentAvatarProps) {
  const agents = useQuery({
    queryKey: agentKeys.all,
    queryFn: ({ signal }) => agentsApi.list(signal),
    refetchInterval: 5000,
    refetchIntervalInBackground: false,
  });
  const agent = agents.data?.items?.find((item) => item.id === props.id);
  return (
    <StaticAgentAvatar
      {...props}
      avatar={props.avatar ?? agent?.avatar}
      mood={props.mood ?? agent?.mood}
      activity={props.activity ?? agent?.activity}
      pendingApprovalCount={
        props.pendingApprovalCount ?? agent?.pendingApprovalCount
      }
      lastOutcome={props.lastOutcome ?? agent?.lastOutcome}
      lastOutcomeAt={props.lastOutcomeAt ?? agent?.lastOutcomeAt}
    />
  );
}

function StaticAgentAvatar({
  id,
  avatar,
  mood,
  activity,
  pendingApprovalCount,
  lastOutcome,
  lastOutcomeAt,
  size = 44,
}: AgentAvatarProps) {
  return (
    <BotAvatar
      id={id}
      avatar={avatar}
      mood={mood}
      activity={activity}
      pendingApprovalCount={pendingApprovalCount}
      lastOutcome={lastOutcome}
      lastOutcomeAt={lastOutcomeAt}
      size={size}
    />
  );
}
