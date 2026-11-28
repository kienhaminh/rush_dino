import type { TeamMessage } from "../../team-activity/api";
import type { Message } from "../api";

export type AgentNoteGroup = {
  id: string;
  createdAt: string;
  targetAgentIds: string[];
  items: TeamMessage[];
};

const NON_AGENT_SOURCES = new Set(["operator", "user", "loop"]);
const MAIN_OR_USER_TARGETS = new Set(["operator", "user", "main"]);

export function isAgentToAgentDispatch(item: TeamMessage): boolean {
  return (
    !NON_AGENT_SOURCES.has(item.from_agent) &&
    !MAIN_OR_USER_TARGETS.has(item.to_agent)
  );
}

export function groupAgentNotesByMessageIndex(
  messages: Pick<Message, "id" | "created_at">[],
  teamMessages: TeamMessage[],
): Map<number, AgentNoteGroup[]> {
  const result = new Map<number, AgentNoteGroup[]>();
  if (messages.length === 0 || teamMessages.length === 0) return result;

  const parsedMessages = messages.map((message, index) => ({
    index,
    timeMs: Date.parse(message.created_at),
  }));
  const firstValid = parsedMessages.find((entry) => !Number.isNaN(entry.timeMs));
  if (!firstValid) return result;
  const earliestMs = firstValid.timeMs;

  const dispatches = teamMessages
    .map((item) => ({ item, timeMs: Date.parse(item.created_at) }))
    .filter(
      ({ item, timeMs }) =>
        isAgentToAgentDispatch(item) &&
        !Number.isNaN(timeMs) &&
        timeMs >= earliestMs,
    )
    .sort((a, b) => a.timeMs - b.timeMs);

  if (dispatches.length === 0) return result;

  const buckets = new Map<number, TeamMessage[]>();
  for (const { item, timeMs } of dispatches) {
    let targetIndex = 0;
    for (const entry of parsedMessages) {
      if (!Number.isNaN(entry.timeMs) && entry.timeMs <= timeMs) {
        targetIndex = entry.index;
      }
    }
    const existing = buckets.get(targetIndex);
    if (existing) existing.push(item);
    else buckets.set(targetIndex, [item]);
  }

  for (const [index, items] of buckets) {
    const first = items[0];
    if (!first) continue;
    const targetAgentIds: string[] = [];
    const seen = new Set<string>();
    for (const item of items) {
      if (!seen.has(item.to_agent)) {
        seen.add(item.to_agent);
        targetAgentIds.push(item.to_agent);
      }
    }
    result.set(index, [
      {
        id: `agent-note-${index}-${first.id}`,
        createdAt: first.created_at,
        targetAgentIds,
        items,
      },
    ]);
  }

  return result;
}
