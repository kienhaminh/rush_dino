import { Button } from "@/components/ui/button";
import {
  Empty,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
  EmptyDescription,
  EmptyContent,
} from "@/components/ui/empty";
import { useState } from "react";
import {
  ArrowUpLeft,
  Calendar,
  GitBranch,
  List,
  MessageSquare,
  RotateCw,
  Search,
  Sparkles,
} from "lucide-react";
import { MascotAvatar } from "./MascotAvatar";

const STARTER_POOL: Array<{
  prompt: string;
  icon: typeof Sparkles;
}> = [
  { prompt: "What can you do on this machine?", icon: Sparkles },
  { prompt: "Draft a multi-step Workflow for me", icon: GitBranch },
  { prompt: "Schedule a daily standup summary at 9am", icon: Calendar },
  { prompt: "Summarize what my agents did today", icon: List },
  { prompt: "Search the web and brief me on a topic", icon: Search },
  { prompt: "Help me draft a message to my team", icon: MessageSquare },
];

function getGreeting(): string {
  const hour = new Date().getHours();
  if (hour >= 5 && hour < 12) return "Good morning.";
  if (hour >= 12 && hour < 18) return "Good afternoon.";
  return "Good evening.";
}

export function EmptyChatState({
  onPick,
  compact = false,
}: {
  onPick: (prompt: string) => void;
  compact?: boolean;
}) {
  const [starters, setStarters] = useState(() => STARTER_POOL.slice(0, 3));
  const greeting = getGreeting();

  const handleShuffle = () => {
    const currentPrompts = new Set(starters.map((s) => s.prompt));
    const available = STARTER_POOL.filter((s) => !currentPrompts.has(s.prompt));
    // Shuffle and pick 3
    const shuffled = [...available].sort(() => Math.random() - 0.5).slice(0, 3);
    setStarters(shuffled);
  };

  return (
    <Empty className="chat-empty h-full gap-6 border-0">
      <EmptyHeader>
        <EmptyMedia>
          <MascotAvatar size={compact ? 56 : 88} />
        </EmptyMedia>
        <EmptyTitle className="text-[26px] font-semibold">
          {greeting}
        </EmptyTitle>
        <EmptyDescription className="text-[15px] text-foreground">
          What can I help you with today?
        </EmptyDescription>
        {!compact && (
          <EmptyDescription>
            Pick a suggestion or choose a provider and model in the composer.
          </EmptyDescription>
        )}
      </EmptyHeader>
      <EmptyContent className="w-full max-w-[420px] gap-2">
        {starters.map(({ prompt, icon: Icon }) => (
          <Button
            key={prompt}
            variant="outline"
            className="h-auto min-h-[38px] w-full justify-start whitespace-normal bg-muted px-3 py-2 text-left font-normal shadow-none"
            onClick={() => onPick(prompt)}
          >
            <Icon data-icon="inline-start" />
            <span>{prompt}</span>
            <ArrowUpLeft
              data-icon="inline-end"
              className="ml-auto opacity-0 group-hover/button:opacity-100"
            />
          </Button>
        ))}
        <Button variant="ghost" onClick={handleShuffle}>
          <RotateCw data-icon="inline-start" />
          More ideas
        </Button>
      </EmptyContent>
    </Empty>
  );
}
