import type { chatApi, Message } from "../api";

export type OutgoingMessage = {
  body: Parameters<typeof chatApi.submit>[0];
  createdAt: string;
  previousIds: Set<string>;
};

/** Admission can finish before the user message reaches the conversation ledger. */
export function isOutgoingRecorded(
  outgoing: OutgoingMessage,
  messages: Message[],
  traceId?: string | null,
): boolean {
  return messages.some(
    (message) =>
      message.role === "user" &&
      !outgoing.previousIds.has(message.id) &&
      message.content === outgoing.body.message &&
      (!traceId || !message.traceId || message.traceId === traceId),
  );
}
