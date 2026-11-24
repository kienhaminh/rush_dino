import { Badge } from "@/components/ui/badge";
import type { AgentMood } from "./api";

type BadgeVariant =
  | "default"
  | "secondary"
  | "attention"
  | "positive"
  | "destructive"
  | "outline";

const MOOD_META: Record<AgentMood, { label: string; variant: BadgeVariant }> = {
  idle: { label: "Idle", variant: "outline" },
  focused: { label: "Focused", variant: "positive" },
  researching: { label: "Researching", variant: "secondary" },
  collaborating: { label: "Collaborating", variant: "positive" },
  waiting_approval: { label: "Waiting approval", variant: "attention" },
  blocked: { label: "Blocked", variant: "destructive" },
};

export function AgentMoodBadge({
  mood = "idle",
  title,
}: {
  mood?: AgentMood;
  title?: string | null;
}) {
  const meta = MOOD_META[mood] ?? MOOD_META.idle;
  return (
    <Badge
      variant={meta.variant}
      data-mood={mood}
      title={title ?? meta.label}
    >
      {meta.label}
    </Badge>
  );
}
