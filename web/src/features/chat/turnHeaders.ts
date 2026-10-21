import type { Message } from "./api";

/**
 * Where each turn's steps go: above its first reply. A run can post several replies,
 * and the first may lack a trace link, so the turn takes any trace among them.
 */
export function turnHeaders(
  messages: Pick<Message, "role" | "traceId">[],
  activeTraceId?: string | null,
): Map<number, string> {
  const headers = new Map<number, string>();
  const placed = new Set<string>();
  let first: number | null = null;
  messages.forEach((message, index) => {
    if (message.role === "user") {
      first = null;
      return;
    }
    first ??= index;
    const traceId = message.traceId;
    if (!traceId || traceId === activeTraceId) return;
    if (placed.has(traceId) || headers.has(first)) return;
    headers.set(first, traceId);
    placed.add(traceId);
  });
  return headers;
}
