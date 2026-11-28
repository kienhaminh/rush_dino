import { expect, test } from "bun:test";
import type { TeamMessage } from "../../team-activity/api";
import { groupAgentNotesByMessageIndex } from "./agentMessageNotes";

function makeTeamMessage(
  id: string,
  from_agent: string,
  to_agent: string,
  created_at: string,
): TeamMessage {
  return {
    id,
    from_agent,
    to_agent,
    content: `msg ${id}`,
    read: false,
    created_at,
    state: "processed",
    reply_to_message_id: null,
    failure_reason: null,
  };
}

test("groups 3 agent dispatches between chat turns with unique target agent IDs", () => {
  const messages = [
    { id: "u1", created_at: "2026-11-26T10:00:00Z" },
    { id: "a1", created_at: "2026-11-26T10:01:00Z" },
  ];
  const team = [
    makeTeamMessage("t1", "main", "researcher", "2026-11-26T10:00:10Z"),
    makeTeamMessage("t2", "main", "architect", "2026-11-26T10:00:20Z"),
    makeTeamMessage("t3", "architect", "builder", "2026-11-26T10:00:30Z"),
  ];

  const grouped = groupAgentNotesByMessageIndex(messages, team);
  expect(grouped.size).toBe(1);
  const slot = grouped.get(0);
  expect(slot).toHaveLength(1);
  expect(slot![0].targetAgentIds).toEqual([
    "researcher",
    "architect",
    "builder",
  ]);
  expect(slot![0].items.map((item) => item.id)).toEqual(["t1", "t2", "t3"]);
});

test("deduplicates repeated messages to the same agent within one slot", () => {
  const messages = [
    { id: "u1", created_at: "2026-11-26T10:00:00Z" },
    { id: "a1", created_at: "2026-11-26T10:01:00Z" },
  ];
  const team = [
    makeTeamMessage("t1", "main", "researcher", "2026-11-26T10:00:10Z"),
    makeTeamMessage("t2", "main", "researcher", "2026-11-26T10:00:25Z"),
    makeTeamMessage("t3", "researcher", "reviewer", "2026-11-26T10:00:40Z"),
  ];

  const grouped = groupAgentNotesByMessageIndex(messages, team);
  const slot = grouped.get(0)!;
  expect(slot[0].targetAgentIds).toEqual(["researcher", "reviewer"]);
  expect(slot[0].items).toHaveLength(3);
});

test("ignores operator, user, loop, back-to-main, and older dispatches", () => {
  const messages = [
    { id: "u1", created_at: "2026-11-26T10:00:00Z" },
    { id: "a1", created_at: "2026-11-26T10:05:00Z" },
  ];
  const team = [
    makeTeamMessage("old", "main", "researcher", "2026-11-26T09:59:59Z"),
    makeTeamMessage("op", "operator", "researcher", "2026-11-26T10:00:10Z"),
    makeTeamMessage("usr", "user", "researcher", "2026-11-26T10:00:15Z"),
    makeTeamMessage("lp", "loop", "researcher", "2026-11-26T10:00:20Z"),
    makeTeamMessage("back", "researcher", "main", "2026-11-26T10:00:25Z"),
    makeTeamMessage("op_to", "researcher", "operator", "2026-11-26T10:00:30Z"),
  ];

  const grouped = groupAgentNotesByMessageIndex(messages, team);
  expect(grouped.size).toBe(0);
});
