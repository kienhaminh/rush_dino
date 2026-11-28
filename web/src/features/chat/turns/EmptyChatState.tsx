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
import { ArrowUpLeft, Sparkles } from "lucide-react";
import { MascotAvatar } from "@/components/conversation/MascotAvatar";

const STARTER_PROMPTS = [
  "What can you do on this machine?",
  "Summarize what my agents did today",
];

export function EmptyChatState({
  onPick,
  compact = false,
}: {
  onPick: (prompt: string) => void;
  compact?: boolean;
}) {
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
      <EmptyContent className="w-full max-w-[420px]">
        <div className="flex w-full flex-col rounded-xl bg-item p-1">
          {STARTER_PROMPTS.map((prompt) => (
            <Button
              key={prompt}
              variant="ghost"
              size="row"
              className="w-full justify-start text-left"
              onClick={() => onPick(prompt)}
            >
              <Sparkles data-icon="inline-start" />
              <span className="min-w-0 flex-1 font-medium text-foreground">
                {prompt}
              </span>
              <ArrowUpLeft
                data-icon="inline-end"
                className="ml-auto opacity-0 transition-opacity group-hover/button:opacity-100 group-focus-visible/button:opacity-100"
              />
            </Button>
          ))}
        </div>
      </EmptyContent>
    </Empty>
  );
}
