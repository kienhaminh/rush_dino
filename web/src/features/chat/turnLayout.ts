import type { Message } from "./api";

/** A timestamped trace note, used by the task timeline. */
export type TurnNote = { id: string; text: string; at: string };

type TurnMessage = Pick<
  Message,
  "id" | "role" | "content" | "created_at" | "traceId" | "tool_calls"
>;

/** Messages stay visible independently of run status; traces open on demand. */
export function turnLayout(
  messages: TurnMessage[],
  activeTraceId?: string | null,
) {
  const traceIds = new Map<number, string>();
  const consecutive = new Set<number>();
  const layOut = (turn: [number, TurnMessage][], fallback?: string | null) => {
    const traceId =
      turn.map(([, message]) => message.traceId).find(Boolean) ?? fallback;
    turn.forEach(([index, message]) => {
      const messageTraceId = message.traceId || traceId;
      if (message.role === "assistant" && messageTraceId)
        traceIds.set(index, messageTraceId);
    });
  };

  let turn: [number, TurnMessage][] = [];
  messages.forEach((message, index) => {
    if (message.role === "user") {
      layOut(turn);
      turn = [];
    }
    turn.push([index, message]);
    const previous = messages[index - 1];
    if (
      previous &&
      previous.role === message.role &&
      new Date(previous.created_at).toDateString() ===
        new Date(message.created_at).toDateString()
    )
      consecutive.add(index);
  });
  layOut(turn, activeTraceId);
  return { traceIds, consecutive };
}
