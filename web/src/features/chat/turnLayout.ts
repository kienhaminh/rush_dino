import type { Message } from "./api";

/** A line Dino wrote before a tool call; it reads as a step, not an answer. */
export type TurnNote = { id: string; text: string; at: string };

type TurnMessage = Pick<
  Message,
  "id" | "role" | "content" | "created_at" | "traceId" | "tool_calls"
>;

/**
 * How the chat lays out each turn. The steps head the
 * turn's first answer; a run can post several replies, and the first may lack a
 * trace link, so the turn takes any trace among them. What Dino says before a
 * tool call joins the steps, unless the turn ended there and it is the answer.
 */
export function turnLayout(
  messages: TurnMessage[],
  activeTraceId?: string | null,
) {
  const headers = new Map<number, string>();
  const notes = new Map<number, TurnNote[]>();
  const hidden = new Set<number>();
  let activeNotes: TurnNote[] = [];
  let activeHeaderIndex: number | null = null;
  const placed = new Set<string>();

  const layOut = (
    turn: [number, TurnMessage][],
    pendingTraceId?: string | null,
  ) => {
    const traceId =
      turn.map(([, m]) => m.traceId).find(Boolean) ?? pendingTraceId;
    if (!traceId || placed.has(traceId)) return;
    placed.add(traceId);
    const live = traceId === activeTraceId;
    const lines = turn.filter(
      ([, m], n) => m.tool_calls?.length && (live || n < turn.length - 1),
    );
    const turnNotes = lines.map(([, m]) => ({
      id: m.id,
      text: m.content,
      at: m.created_at,
    }));
    lines.forEach(([i]) => hidden.add(i));
    if (live) {
      activeHeaderIndex = turn.find(([i]) => !hidden.has(i))?.[0] ?? null;
      activeNotes = turnNotes;
      return;
    }
    const first = turn.find(([i]) => !hidden.has(i))?.[0];
    if (first == null) return;
    headers.set(first, traceId);
    if (turnNotes.length) notes.set(first, turnNotes);
  };

  let turn: [number, TurnMessage][] = [];
  messages.forEach((message, index) => {
    if (message.role !== "user") {
      turn.push([index, message]);
      return;
    }
    layOut(turn);
    turn = [];
  });
  layOut(turn, activeTraceId);
  return { headers, notes, hidden, activeNotes, activeHeaderIndex };
}
