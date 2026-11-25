import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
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
  List,
  MessageSquare,
  RotateCw,
  Search,
  Sparkles,
} from "lucide-react";
import { MascotAvatar } from "./MascotAvatar";

const STARTER_POOL: Array<{
  prompt: string;
  hint: string;
  icon: typeof Sparkles;
}> = [
  {
    prompt: "What can you do on this machine?",
    hint: "Inspect connected providers and local CLI tools.",
    icon: Sparkles,
  },
  {
    prompt: "Draft a plan for my week",
    hint: "Repeatable structure you can review and adjust fast.",
    icon: List,
  },
  {
    prompt: "Summarize what my agents did today",
    hint: "Roll up teammate runs, inbox messages, and proof.",
    icon: List,
  },
  {
    prompt: "Search the web and brief me on a topic",
    hint: "Cited notes grounded in primary sources.",
    icon: Search,
  },
  {
    prompt: "Help me draft a message to my team",
    hint: "Turn rough bullets into a crisp handoff.",
    icon: MessageSquare,
  },
];

export function EmptyChatState({
  onPick,
  compact = false,
}: {
  onPick: (prompt: string) => void;
  compact?: boolean;
}) {
  const [starters, setStarters] = useState(() => STARTER_POOL.slice(0, 3));

  const handleShuffle = () => {
    const currentPrompts = new Set(starters.map((s) => s.prompt));
    const available = STARTER_POOL.filter((s) => !currentPrompts.has(s.prompt));
    const shuffled = [...available].sort(() => Math.random() - 0.5).slice(0, 3);
    setStarters(shuffled);
  };

  return (
    <Empty className="min-h-full" variant="plain" size="lg">
      <EmptyHeader>
        <EmptyMedia>
          <MascotAvatar size={compact ? 64 : 88} />
        </EmptyMedia>
        <Badge variant="outline">Main bot · Chief of Staff</Badge>
        <EmptyTitle>
          <h2>Talk to Dino</h2>
        </EmptyTitle>
        <EmptyDescription>
          Your default workspace bot. Ask directly here, or pick a specialist
          bot on the left.
        </EmptyDescription>
      </EmptyHeader>
      <EmptyContent className="w-full max-w-[460px]">
        <div className="flex w-full flex-col gap-2">
          <span className="self-start text-xs font-medium tracking-wider text-muted-foreground uppercase">
            Your first job
          </span>
          {starters.map(({ prompt, hint, icon: Icon }) => (
            <Button
              key={prompt}
              variant="outline"
              size="row"
              className="w-full min-h-12 justify-start text-left"
              onClick={() => onPick(prompt)}
            >
              <Icon data-icon="inline-start" className="mt-0.5 self-start" />
              <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                <span className="font-medium text-foreground">{prompt}</span>
                <span className="text-xs font-normal text-muted-foreground">
                  {hint}
                </span>
              </span>
              <ArrowUpLeft
                data-icon="inline-end"
                className="ml-auto opacity-0 transition-opacity group-hover/button:opacity-100 group-focus-visible/button:opacity-100"
              />
            </Button>
          ))}
          <Button variant="ghost" size="sm" onClick={handleShuffle}>
            <RotateCw data-icon="inline-start" />
            More ideas
          </Button>
        </div>
      </EmptyContent>
    </Empty>
  );
}
