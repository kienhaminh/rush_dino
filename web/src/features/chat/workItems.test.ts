import { expect, test } from "bun:test";
import type { BotTask } from "@/features/board/api";
import type { AttentionItem } from "@/features/home/attentionApi";
import { workItems } from "./workItems";

function task(
  id: string,
  status: BotTask["status"],
  fields: Partial<BotTask> = {},
): BotTask {
  return {
    id,
    title: id,
    status,
    description: "",
    priority: "medium",
    assignedAgent: "scout",
    position: 0,
    labels: [],
    createdBy: "main",
    createdAt: "2026-11-01T00:00:00Z",
    updatedAt: "2026-11-02T00:00:00Z",
    ...fields,
  };
}

test("Dino starts with Attention, then active tasks and most recently completed work", () => {
  const waiting: AttentionItem = {
    id: "approval",
    kind: "approval",
    title: "Approve a change",
    severity: "high",
    detail: "",
    timestamp: "2026-11-04T00:00:00Z",
  };
  const tasks = [
    task("done earlier, edited later", "done", {
      completedAt: "2026-11-03T00:00:00Z",
      updatedAt: "2026-11-09T00:00:00Z",
    }),
    task("legacy done", "done", { updatedAt: "2026-11-05T00:00:00Z" }),
    task("queued", "backlog"),
    task("in progress", "in_progress", { assignedAgent: "main" }),
    task("blocked", "blocked", { assignedAgent: null }),
    task("in review", "review"),
  ];

  expect(
    workItems(tasks, [waiting], "main").map(({ kind, title, mark }) => [
      kind,
      title,
      mark,
    ]),
  ).toEqual([
    ["attention", "Approve a change", "waiting"],
    ["task", "in progress", "running"],
    ["task", "blocked", "waiting"],
    ["task", "in review", "running"],
    ["task", "legacy done", "done"],
    ["task", "done earlier, edited later", "done"],
  ]);
});

test("a peer sees only its own active and completed tasks", () => {
  const tasks = [
    task("owned", "review"),
    task("own completed", "done"),
    task("main", "in_progress", { assignedAgent: "main" }),
    task("unassigned", "blocked", { assignedAgent: null }),
    task("queued", "backlog"),
  ];

  expect(workItems(tasks, [], "scout").map(({ id }) => id)).toEqual([
    "owned",
    "own completed",
  ]);
});
