import { cn } from "@/lib/utils";
import type { AgentMood } from "./api";
import {
  SHAPE_PATHS,
  deriveBotVisualState,
  resolveBotAvatar,
  type BotAvatarExpression,
  type BotAvatarSpec,
  type BotVisualState,
} from "./botAvatarData";
import "./BotAvatar.css";

function Eyes({
  expression,
  stroke,
  shapeY = 31,
}: {
  expression: BotAvatarExpression;
  stroke: string;
  shapeY?: number;
}) {
  const y = shapeY;
  switch (expression) {
    case "happy":
      return (
        <g
          className="bot-avatar-eyes"
          stroke={stroke}
          strokeWidth="2.8"
          strokeLinecap="round"
          fill="none"
        >
          <path d={`M19 ${y + 1} Q23 ${y - 5} 27 ${y + 1}`} />
          <path d={`M37 ${y + 1} Q41 ${y - 5} 45 ${y + 1}`} />
        </g>
      );
    case "laughing":
      return (
        <g
          className="bot-avatar-eyes"
          stroke={stroke}
          strokeWidth="2.8"
          strokeLinecap="round"
          strokeLinejoin="round"
          fill="none"
        >
          <path d={`M18 ${y + 2} L23 ${y - 4} L28 ${y + 2}`} />
          <path d={`M36 ${y + 2} L41 ${y - 4} L46 ${y + 2}`} />
        </g>
      );
    case "sleepy":
      return (
        <g
          className="bot-avatar-eyes"
          stroke={stroke}
          strokeWidth="2.6"
          strokeLinecap="round"
          fill="none"
        >
          <path d={`M19 ${y} Q23 ${y + 5} 27 ${y}`} />
          <path d={`M37 ${y} Q41 ${y + 5} 45 ${y}`} />
        </g>
      );
    case "angry":
      return (
        <g className="bot-avatar-eyes">
          <path
            d={`M18 ${y - 6} L27 ${y - 2}`}
            stroke={stroke}
            strokeWidth="2.5"
            strokeLinecap="round"
          />
          <path
            d={`M46 ${y - 6} L37 ${y - 2}`}
            stroke={stroke}
            strokeWidth="2.5"
            strokeLinecap="round"
          />
          <circle cx="23" cy={y + 2} r="2.7" fill={stroke} />
          <circle cx="41" cy={y + 2} r="2.7" fill={stroke} />
        </g>
      );
    case "sad":
      return (
        <g className="bot-avatar-eyes">
          <path
            d={`M18 ${y - 2} L26 ${y - 6}`}
            stroke={stroke}
            strokeWidth="2.3"
            strokeLinecap="round"
          />
          <path
            d={`M46 ${y - 2} L38 ${y - 6}`}
            stroke={stroke}
            strokeWidth="2.3"
            strokeLinecap="round"
          />
          <circle cx="23" cy={y + 2} r="2.6" fill={stroke} />
          <circle cx="41" cy={y + 2} r="2.6" fill={stroke} />
        </g>
      );
    case "surprised":
      return (
        <g className="bot-avatar-eyes">
          <circle
            cx="23"
            cy={y}
            r="4.2"
            fill="none"
            stroke={stroke}
            strokeWidth="2.2"
          />
          <circle
            cx="41"
            cy={y}
            r="4.2"
            fill="none"
            stroke={stroke}
            strokeWidth="2.2"
          />
          <circle cx="23" cy={y} r="1.9" fill={stroke} />
          <circle cx="41" cy={y} r="1.9" fill={stroke} />
        </g>
      );
    case "scared":
      return (
        <g className="bot-avatar-eyes">
          <circle
            cx="23"
            cy={y - 1}
            r="4.6"
            fill="none"
            stroke={stroke}
            strokeWidth="2"
          />
          <circle
            cx="41"
            cy={y + 1}
            r="4.2"
            fill="none"
            stroke={stroke}
            strokeWidth="2"
          />
          <circle cx="23" cy={y - 1} r="1.2" fill={stroke} />
          <circle cx="41" cy={y + 1} r="1.2" fill={stroke} />
        </g>
      );
    case "excited":
      return (
        <g className="bot-avatar-eyes">
          <circle cx="23" cy={y} r="4.1" fill={stroke} />
          <circle cx="41" cy={y} r="4.1" fill={stroke} />
          <circle
            cx="24.2"
            cy={y - 1.4}
            r="1.3"
            fill="var(--signal-foreground)"
            opacity="0.9"
          />
          <circle
            cx="42.2"
            cy={y - 1.4}
            r="1.3"
            fill="var(--signal-foreground)"
            opacity="0.9"
          />
          <circle
            cx="21.6"
            cy={y + 1.5}
            r="0.7"
            fill="var(--signal-foreground)"
            opacity="0.75"
          />
          <circle
            cx="39.6"
            cy={y + 1.5}
            r="0.7"
            fill="var(--signal-foreground)"
            opacity="0.75"
          />
        </g>
      );
    case "proud":
      return (
        <g className="bot-avatar-eyes">
          <path
            d={`M18 ${y - 4} Q23 ${y - 7} 28 ${y - 4}`}
            stroke={stroke}
            strokeWidth="2.1"
            strokeLinecap="round"
            fill="none"
          />
          <path
            d={`M36 ${y - 4} Q41 ${y - 7} 46 ${y - 4}`}
            stroke={stroke}
            strokeWidth="2.1"
            strokeLinecap="round"
            fill="none"
          />
          <path
            d={`M19 ${y + 1} Q23 ${y - 1.5} 27 ${y + 1}`}
            stroke={stroke}
            strokeWidth="2.8"
            strokeLinecap="round"
            fill="none"
          />
          <path
            d={`M37 ${y + 1} Q41 ${y - 1.5} 45 ${y + 1}`}
            stroke={stroke}
            strokeWidth="2.8"
            strokeLinecap="round"
            fill="none"
          />
        </g>
      );
    case "suspicious":
      return (
        <g className="bot-avatar-eyes">
          <path
            d={`M18 ${y - 2} L27 ${y - 1}`}
            stroke={stroke}
            strokeWidth="2.5"
            strokeLinecap="round"
          />
          <path
            d={`M37 ${y - 3} L46 ${y - 5}`}
            stroke={stroke}
            strokeWidth="2.5"
            strokeLinecap="round"
          />
          <circle cx="24.5" cy={y + 1.5} r="2.2" fill={stroke} />
          <circle cx="42.5" cy={y + 1.5} r="2.2" fill={stroke} />
        </g>
      );
    case "unimpressed":
      return (
        <g className="bot-avatar-eyes">
          <line
            x1="18"
            y1={y - 2}
            x2="28"
            y2={y - 2}
            stroke={stroke}
            strokeWidth="2.6"
            strokeLinecap="round"
          />
          <line
            x1="36"
            y1={y - 2}
            x2="46"
            y2={y - 2}
            stroke={stroke}
            strokeWidth="2.6"
            strokeLinecap="round"
          />
          <circle cx="23" cy={y + 1} r="2.2" fill={stroke} />
          <circle cx="41" cy={y + 1} r="2.2" fill={stroke} />
        </g>
      );
    case "confused":
      return (
        <g className="bot-avatar-eyes">
          <circle cx="23" cy={y + 0.5} r="2.5" fill={stroke} />
          <line
            x1="19"
            y1={y - 4.5}
            x2="27"
            y2={y - 3.5}
            stroke={stroke}
            strokeWidth="2.1"
            strokeLinecap="round"
          />
          <circle cx="41" cy={y - 1} r="3.6" fill={stroke} />
          <path
            d={`M36 ${y - 6.5} Q41 ${y - 9} 46 ${y - 5.5}`}
            stroke={stroke}
            strokeWidth="2.1"
            strokeLinecap="round"
            fill="none"
          />
        </g>
      );
    case "curious":
      return (
        <g className="bot-avatar-eyes">
          <circle cx="22.5" cy={y - 0.5} r="3.7" fill={stroke} />
          <circle cx="41.5" cy={y + 1} r="2.4" fill={stroke} />
          <path
            d={`M18 ${y - 6.5} Q22.5 ${y - 8.5} 27 ${y - 6}`}
            stroke={stroke}
            strokeWidth="2"
            strokeLinecap="round"
            fill="none"
          />
        </g>
      );
    case "shy":
      return (
        <g className="bot-avatar-eyes">
          <ellipse cx="23.5" cy={y} rx="2.3" ry="2.9" fill={stroke} />
          <ellipse cx="40.5" cy={y} rx="2.3" ry="2.9" fill={stroke} />
          <ellipse
            cx="17.5"
            cy={y + 5}
            rx="3.2"
            ry="1.9"
            fill="var(--destructive)"
            opacity="0.35"
          />
          <ellipse
            cx="46.5"
            cy={y + 5}
            rx="3.2"
            ry="1.9"
            fill="var(--destructive)"
            opacity="0.35"
          />
        </g>
      );
    case "attentive":
      return (
        <g className="bot-avatar-eyes">
          <ellipse cx="23" cy={y} rx="2.8" ry="3.8" fill={stroke} />
          <ellipse cx="41" cy={y} rx="2.8" ry="3.8" fill={stroke} />
          <circle
            cx="24"
            cy={y - 1.3}
            r="1"
            fill="var(--signal-foreground)"
            opacity="0.75"
          />
          <circle
            cx="42"
            cy={y - 1.3}
            r="1"
            fill="var(--signal-foreground)"
            opacity="0.75"
          />
        </g>
      );
    case "neutral":
    default:
      return (
        <g className="bot-avatar-eyes">
          <circle cx="23" cy={y} r="3.1" fill={stroke} />
          <circle cx="41" cy={y} r="3.1" fill={stroke} />
        </g>
      );
  }
}

export function BotAvatar({
  id,
  avatar,
  mood = "idle",
  pendingApprovalCount = 0,
  lastCompletedAt,
  visualStateOverride,
  size = 36,
  className,
}: {
  id: string;
  avatar?: BotAvatarSpec | null;
  mood?: AgentMood;
  pendingApprovalCount?: number;
  lastCompletedAt?: string | null;
  visualStateOverride?: BotVisualState;
  size?: number;
  className?: string;
}) {
  const resolved = resolveBotAvatar(id, avatar);
  const visualState =
    visualStateOverride ??
    deriveBotVisualState({ mood, pendingApprovalCount, lastCompletedAt });
  const eyeY =
    resolved.shape === "triangle"
      ? 35
      : resolved.shape === "droplet"
        ? 36
        : 31;

  return (
    <span
      className={cn("bot-avatar", className)}
      data-state={visualState}
      data-shape={resolved.shape}
      data-expression={resolved.expression}
      data-color={resolved.color.id}
      style={{ width: size, height: size }}
      aria-hidden="true"
    >
      <svg
        viewBox="0 0 64 64"
        className="bot-avatar-svg"
        role="img"
        aria-hidden="true"
      >
        <path
          d={SHAPE_PATHS[resolved.shape]}
          fill={resolved.color.hex}
          stroke="var(--border)"
          strokeOpacity={resolved.color.id === "cream" ? 0.9 : 0.25}
          strokeWidth="1.5"
        />
        <Eyes
          expression={resolved.expression}
          stroke={resolved.color.eye}
          shapeY={eyeY}
        />
      </svg>
      {visualState === "notification" ? (
        <span
          className="bot-avatar-notification"
          title="Needs your attention"
        />
      ) : null}
      {visualState === "thinking" ? (
        <span className="bot-avatar-badge" data-kind="thinking">
          •••
        </span>
      ) : visualState === "blocked" ? (
        <span className="bot-avatar-badge" data-kind="blocked">
          !
        </span>
      ) : visualState === "done" ? (
        <span className="bot-avatar-badge" data-kind="done">
          ✓
        </span>
      ) : null}
    </span>
  );
}
