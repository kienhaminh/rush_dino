import { useState } from "react";
import { RotateCcw, Shuffle } from "lucide-react";
import { Button } from "@/components/ui/button";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { cn } from "@/lib/utils";
import {
  BOT_AVATAR_COLORS,
  BOT_AVATAR_EXPRESSIONS,
  BOT_AVATAR_SHAPES,
  EXPRESSION_LABELS,
  SHAPE_LABELS,
  SHAPE_PATHS,
  randomBotAvatar,
  resolveBotAvatar,
  type BotAvatarSpec,
  type BotVisualState,
} from "./botAvatarData";
import { BotAvatar } from "./BotAvatar";

const PREVIEW_STATES: { value: BotVisualState; label: string }[] = [
  { value: "idle", label: "Idle" },
  { value: "thinking", label: "Thinking" },
  { value: "orbit", label: "Orbit" },
  { value: "notification", label: "Needs you" },
  { value: "blocked", label: "Blocked" },
  { value: "done", label: "Done" },
];

export function AvatarStudioPicker({
  botId,
  value,
  onChange,
}: {
  botId: string;
  value: BotAvatarSpec;
  onChange: (next: BotAvatarSpec) => void;
}) {
  const [previewState, setPreviewState] = useState<BotVisualState>("idle");
  const resolved = resolveBotAvatar(botId, value);
  const seededDefault = resolveBotAvatar(botId, null);

  return (
    <div
      className="flex flex-col gap-3 rounded-lg border border-border bg-muted/30 p-3"
      aria-label="Avatar studio"
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <BotAvatar
            id={botId}
            avatar={{
              shape: resolved.shape,
              expression: resolved.expression,
              color: resolved.color.id,
            }}
            visualStateOverride={previewState}
            size={60}
          />
          <div className="flex flex-col gap-1">
            <span className="text-xs font-medium text-foreground">
              {SHAPE_LABELS[resolved.shape]} ·{" "}
              {EXPRESSION_LABELS[resolved.expression]} · {resolved.color.label}
            </span>
            <ToggleGroup
              variant="segmented"
              size="sm"
              className="flex-wrap"
              value={[previewState]}
              aria-label="Preview avatar mood state"
              onValueChange={(vals) => {
                const next = vals[0] as BotVisualState | undefined;
                if (next && PREVIEW_STATES.some((s) => s.value === next)) {
                  setPreviewState(next);
                }
              }}
            >
              {PREVIEW_STATES.map((state) => (
                <ToggleGroupItem key={state.value} value={state.value}>
                  {state.label}
                </ToggleGroupItem>
              ))}
            </ToggleGroup>
          </div>
        </div>
        <div className="flex items-center gap-1.5">
          <Button
            type="button"
            size="sm"
            variant="ghost"
            onClick={() =>
              onChange({
                shape: seededDefault.shape,
                expression: seededDefault.expression,
                color: seededDefault.color.id,
              })
            }
          >
            <RotateCcw className="size-3.5" />
            Reset
          </Button>
          <Button
            type="button"
            size="sm"
            variant="outline"
            onClick={() => onChange(randomBotAvatar())}
          >
            <Shuffle className="size-3.5" />
            Randomize
          </Button>
        </div>
      </div>

      <div className="flex flex-col gap-1.5">
        <span className="text-xs font-medium text-muted-foreground">
          Body shape
        </span>
        <div
          className="grid grid-cols-4 gap-1.5"
          role="group"
          aria-label="Avatar body shape"
        >
          {BOT_AVATAR_SHAPES.map((shape) => {
            const active = resolved.shape === shape;
            return (
              <button
                key={shape}
                type="button"
                aria-label={SHAPE_LABELS[shape]}
                title={SHAPE_LABELS[shape]}
                aria-pressed={active}
                onClick={() =>
                  onChange({
                    shape,
                    expression: resolved.expression,
                    color: resolved.color.id,
                  })
                }
                className={cn(
                  "flex flex-col items-center justify-center gap-1 rounded-md border p-1.5 text-xs transition-colors hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                  active
                    ? "border-foreground bg-card text-foreground"
                    : "border-border bg-transparent text-muted-foreground",
                )}
              >
                <svg
                  viewBox="0 0 64 64"
                  className="size-6"
                  aria-hidden="true"
                >
                  <path
                    d={SHAPE_PATHS[shape]}
                    fill="currentColor"
                    fillOpacity={active ? 0.9 : 0.45}
                  />
                </svg>
                <span className="w-full truncate text-center text-xs">
                  {SHAPE_LABELS[shape]}
                </span>
              </button>
            );
          })}
        </div>
      </div>

      <div className="flex flex-col gap-1.5">
        <span className="text-xs font-medium text-muted-foreground">
          Expression
        </span>
        <div
          className="grid grid-cols-4 gap-1.5"
          role="group"
          aria-label="Avatar expression"
        >
          {BOT_AVATAR_EXPRESSIONS.map((expression) => {
            const active = resolved.expression === expression;
            return (
              <button
                key={expression}
                type="button"
                aria-label={EXPRESSION_LABELS[expression]}
                title={EXPRESSION_LABELS[expression]}
                aria-pressed={active}
                onClick={() =>
                  onChange({
                    shape: resolved.shape,
                    expression,
                    color: resolved.color.id,
                  })
                }
                className={cn(
                  "flex items-center gap-1.5 rounded-md border px-2 py-1 text-left text-xs transition-colors hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                  active
                    ? "border-foreground bg-card font-medium text-foreground"
                    : "border-border bg-transparent text-muted-foreground",
                )}
              >
                <BotAvatar
                  id={botId}
                  avatar={{
                    shape: resolved.shape,
                    expression,
                    color: resolved.color.id,
                  }}
                  visualStateOverride="idle"
                  size={22}
                />
                <span className="min-w-0 truncate">
                  {EXPRESSION_LABELS[expression]}
                </span>
              </button>
            );
          })}
        </div>
      </div>

      <div className="flex flex-col gap-1.5">
        <span className="text-xs font-medium text-muted-foreground">
          Colour
        </span>
        <div
          className="flex flex-wrap gap-1.5"
          role="radiogroup"
          aria-label="Avatar colour"
        >
          {BOT_AVATAR_COLORS.map((color) => {
            const active = resolved.color.id === color.id;
            return (
              <button
                key={color.id}
                type="button"
                role="radio"
                aria-checked={active}
                aria-label={color.label}
                title={color.label}
                onClick={() =>
                  onChange({
                    shape: resolved.shape,
                    expression: resolved.expression,
                    color: color.id,
                  })
                }
                className={cn(
                  "grid size-6 place-items-center rounded-full border border-border transition-transform hover:scale-110 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
                  active &&
                    "ring-2 ring-foreground ring-offset-2 ring-offset-background",
                )}
              >
                <svg
                  viewBox="0 0 24 24"
                  className="size-full rounded-full"
                  aria-hidden="true"
                >
                  <circle cx="12" cy="12" r="12" fill={color.hex} />
                </svg>
              </button>
            );
          })}
        </div>
      </div>
    </div>
  );
}
