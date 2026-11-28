import type { AgentMood } from "./api";
import type { BotAvatarSpec } from "./botAvatarData";
import { BotAvatar } from "./BotAvatar";

export function AgentAvatar({
  id,
  avatar,
  mood,
  pendingApprovalCount,
  lastCompletedAt,
  size = 44,
}: {
  id: string;
  name?: string;
  avatar?: BotAvatarSpec | null;
  mood?: AgentMood;
  pendingApprovalCount?: number;
  lastCompletedAt?: string | null;
  size?: number;
}) {
  return (
    <BotAvatar
      id={id}
      avatar={avatar}
      mood={mood}
      pendingApprovalCount={pendingApprovalCount}
      lastCompletedAt={lastCompletedAt}
      size={size}
    />
  );
}
