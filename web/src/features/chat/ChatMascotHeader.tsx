import { Badge } from "@/components/ui/badge";
import { LottieAvatar } from "../agents/AgentAvatar";
import mascotAnimation from "../../../../docs/brand/mascot/pocket-rex.lottie.json";

export function ChatMascotHeader({ compact = false }: { compact?: boolean }) {
  return (
    <div
      className={compact ? "flex shrink-0 items-center gap-2" : "chat-mascot"}
    >
      <LottieAvatar
        data={mascotAnimation}
        size={compact ? 44 : 56}
        framed={false}
      />
      <Badge variant="secondary">Dino</Badge>
    </div>
  );
}
