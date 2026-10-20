import type { Span } from "../chat/MessageTrace";
import {
  desktopSent,
  desktopStory,
  direct,
  group,
  webSent,
  webStory,
  type Surface,
} from "./conversationScript";
import { storyTimes, traceStart, type ThinkingStory } from "./sampleTraces";

// What the server and the agent do behind each turn, on the same clock as
// the conversation. Names match the code in crates/server and crates/agent.

export type BackendStage =
  | "ingress"
  | "lane"
  | "context"
  | "model"
  | "tools"
  | "wait"
  | "persist"
  | "deliver";

export const backendStages: {
  id: BackendStage;
  label: string;
  detail: string;
}[] = [
  { id: "ingress", label: "Receive", detail: "WebSocket, HTTP, Telegram poll" },
  { id: "lane", label: "Admit run", detail: "One lane per conversation" },
  { id: "context", label: "Build prompt", detail: "Epoch, skills, recall" },
  { id: "model", label: "Model call", detail: "ReAct loop" },
  { id: "tools", label: "Tools", detail: "Danger gate, sandbox" },
  { id: "wait", label: "Wait for you", detail: "Run paused" },
  { id: "persist", label: "Save turn", detail: "Message, trace, usage" },
  { id: "deliver", label: "Deliver", detail: "Stream, poll, outbox" },
];

export type BackendStep = {
  at: number;
  stage: BackendStage;
  surface: Surface;
  title: string;
  /** The code path, as it is named in the repository. */
  code: string;
  /** Not built yet: the scenario shows the intended design. */
  planned?: boolean;
};

const offset = (span: Span) => Date.parse(span.startedAt) - traceStart;

function toolInput(span: Span) {
  try {
    const input = JSON.parse(span.inputExcerpt ?? "{}") as Record<
      string,
      unknown
    >;
    const value = ["path", "query", "url", "command", "pattern", "title"]
      .map((key) => input[key])
      .find((item) => typeof item === "string");
    return typeof value === "string" ? value : "";
  } catch {
    return "";
  }
}

/** One step per model and tool call in the recorded trace. */
function loopSteps(
  story: ThinkingStory,
  sent: number,
  surface: Surface,
): BackendStep[] {
  return story.spans
    .filter((span) => span.kind === "llm_call" || span.kind === "tool_call")
    .map((span) => {
      // The prompt is built first, so the loop starts just after it.
      const at = sent + Math.max(offset(span), 400);
      if (span.kind === "llm_call")
        return {
          at,
          stage: "model",
          surface,
          title: "Asks the model what to do next",
          code: "react_loop::drive → LlmCall::start (llm_call span)",
        };
      const shell = span.name === "command" || span.name === "bash";
      const input = toolInput(span);
      return {
        at,
        stage: "tools",
        surface,
        title: `Runs ${span.name}${input ? `: ${input}` : ""}`,
        code: shell
          ? "dispatch_tool_calls → danger_gate → Guard::authorize, then the sandbox"
          : "dispatch_tool_calls (tool_call span)",
      } satisfies BackendStep;
    });
}

/** A Main-conversation turn sent from the Mac app or the web. */
function mainTurn(
  story: ThinkingStory,
  sent: number,
  surface: "desktop" | "web",
): BackendStep[] {
  const end = sent + storyTimes(story).end;
  return [
    surface === "desktop"
      ? {
          at: sent,
          stage: "ingress",
          surface,
          title: "The Mac app sends the message over its chat socket",
          code: "GET /api/ws/chat → ws_chat → engine.submit_ws_run",
        }
      : {
          at: sent,
          stage: "ingress",
          surface,
          title: "The web posts the message to the Main conversation",
          code: 'POST /api/runs { conversationId: "desktop" } → create_run',
        },
    {
      at: sent + 120,
      stage: "lane",
      surface,
      title: "Admits the run to the conversation's lane",
      code: "admit_assistant_run → PendingAssistantRuns → execute_assistant_run",
    },
    {
      at: sent + 240,
      stage: "context",
      surface,
      title: "Builds the prompt and opens the trace",
      code: "prepare_assistant_turn: Epoch::system_message + skills + memory and graph recall",
    },
    ...loopSteps(story, sent, surface),
    {
      at: sent + story.end,
      stage: "deliver",
      surface,
      title: "Streams the answer as it is written",
      code:
        surface === "desktop"
          ? "WsStreamEvent::ChatChunk to the Mac app; the web polls GET /api/conversations/desktop every 1 s"
          : "The web polls GET /api/conversations/desktop every 1 s; the Mac app gets a ChatBroadcastHub frame",
    },
    {
      at: end,
      stage: "persist",
      surface,
      title: "Saves the turn and closes the trace",
      code: "complete_conversation_turn → trace.finish_ok → persist_usage_metric",
    },
  ];
}

const telegramDirect: BackendStep[] = [
  {
    at: direct.sent,
    stage: "ingress",
    surface: "telegram",
    title: "Long polling picks up the message and stores it once",
    code: "poll_loop → getUpdates → ingest_update (INSERT OR IGNORE)",
  },
  {
    at: direct.sent + 120,
    stage: "lane",
    surface: "telegram",
    title: "Binds the chat to its own conversation and starts a run",
    code: "process_inbox → bind_conversation → start_run → submit_http_run_with_overrides",
  },
  {
    at: direct.reaction,
    stage: "deliver",
    surface: "telegram",
    title: "Reacts 👍 and keeps “typing…” alive",
    code: "start_feedback: setMessageReaction, sendChatAction every 4 s",
  },
  {
    at: direct.reaction + 150,
    stage: "context",
    surface: "telegram",
    title: "Builds the prompt for the Telegram conversation",
    code: "prepare_assistant_turn: Epoch::system_message + memory and graph recall",
  },
  {
    at: direct.reaction + 500,
    stage: "model",
    surface: "telegram",
    title: "Asks the model what to do next",
    code: "react_loop::drive → LlmCall::start",
  },
  {
    at: direct.reaction + 900,
    stage: "tools",
    surface: "telegram",
    title: "Runs read: docs/recovery-guide.md",
    code: "dispatch_tool_calls (tool_call span)",
  },
  {
    at: direct.question,
    stage: "wait",
    surface: "telegram",
    title: "Asks in the chat and waits; typing stops",
    code: "The question goes out as a plain message; the run waits for the next message in this chat",
    planned: true,
  },
  {
    at: direct.answered,
    stage: "ingress",
    surface: "telegram",
    title: "Your reply resumes the waiting run",
    code: "The next message in the same chat answers the run instead of starting a new one",
    planned: true,
  },
  {
    at: direct.answerReaction + 300,
    stage: "tools",
    surface: "telegram",
    title: "Runs edit: docs/recovery-guide.md",
    code: "dispatch_tool_calls (tool_call span)",
  },
  {
    at: direct.answerReaction + 900,
    stage: "tools",
    surface: "telegram",
    title: "Runs command: git commit",
    code: "dispatch_tool_calls → danger_gate → Guard::authorize, then the sandbox",
  },
  {
    at: direct.answerReaction + 1600,
    stage: "model",
    surface: "telegram",
    title: "Writes the reply",
    code: "react_loop::drive → LlmCall::start",
  },
  {
    at: direct.reply - 200,
    stage: "persist",
    surface: "telegram",
    title: "Saves the turn and closes the trace",
    code: "complete_conversation_turn → trace.finish_ok → persist_usage_metric",
  },
  {
    at: direct.reply,
    stage: "deliver",
    surface: "telegram",
    title: "Queues the reply and the outbox sends it",
    code: "finish_run → enqueue_text (telegram_outbox) → deliver_pending",
  },
];

const telegramGroup: BackendStep[] = [
  {
    at: group.teammate,
    stage: "ingress",
    surface: "telegram",
    title: "A group message arrives",
    code: "poll_loop → ingest_update → dispatch_group",
  },
  {
    at: group.silent,
    stage: "persist",
    surface: "telegram",
    title: "Not addressed to Dino: observed, no reply",
    code: "mentions_only → observe_telegram_group_message (receipt: observing)",
  },
  {
    at: group.sent,
    stage: "ingress",
    surface: "telegram",
    title: "A mention of the bot arrives",
    code: "poll_loop → ingest_update → dispatch_group",
  },
  {
    at: group.sent + 120,
    stage: "lane",
    surface: "telegram",
    title: "Starts a run in the group's conversation",
    code: "bind_group_conversation → start_run",
  },
  {
    at: group.reaction + 150,
    stage: "context",
    surface: "telegram",
    title: "Builds a group prompt with restricted tools",
    code: "telegram_group_system_message + telegram_group_tooling",
  },
  {
    at: group.reaction + 600,
    stage: "model",
    surface: "telegram",
    title: "Asks the model what to do next",
    code: "react_loop::drive → LlmCall::start",
  },
  {
    at: group.reply - 200,
    stage: "persist",
    surface: "telegram",
    title: "Saves the turn and closes the trace",
    code: "complete_conversation_turn → trace.finish_ok",
  },
  {
    at: group.reply,
    stage: "deliver",
    surface: "telegram",
    title: "Sends the reply to the group",
    code: "enqueue_group_response → telegram_outbox → deliver_pending",
  },
];

export const backendSteps: BackendStep[] = [
  ...mainTurn(desktopStory, desktopSent, "desktop"),
  ...mainTurn(webStory, webSent, "web"),
  ...telegramDirect,
  ...telegramGroup,
].sort((a, b) => a.at - b.at);
