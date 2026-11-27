import type { BotTask } from "@/features/board/api";
import type { AttentionItem } from "@/features/home/attentionApi";

type WorkItem =
  | { kind: "attention"; id: string; title: string; mark: "waiting" }
  | {
      kind: "task";
      id: string;
      title: string;
      mark: "running" | "done" | "waiting";
      task: BotTask;
    };

function completedTime(task: BotTask): number {
  return Date.parse(task.completedAt ?? task.updatedAt);
}

export function workItems(
  tasks: readonly BotTask[],
  attention: readonly AttentionItem[],
  agentId: string,
): WorkItem[] {
  const items: WorkItem[] =
    agentId === "main"
      ? attention.map(({ id, title }) => ({
          kind: "attention",
          id,
          title,
          mark: "waiting",
        }))
      : [];
  const done: BotTask[] = [];
  for (const task of tasks) {
    if (agentId !== "main" && task.assignedAgent !== agentId) continue;
    if (task.status === "backlog") continue;
    if (task.status === "done") {
      done.push(task);
    } else {
      items.push({
        kind: "task",
        id: task.id,
        title: task.title,
        mark: task.status === "blocked" ? "waiting" : "running",
        task,
      });
    }
  }
  for (const task of done.sort((a, b) => completedTime(b) - completedTime(a))) {
    items.push({
      kind: "task",
      id: task.id,
      title: task.title,
      mark: "done",
      task,
    });
  }
  return items;
}
