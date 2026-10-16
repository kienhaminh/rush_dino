import type { WorkflowNode } from "./api";

export type NodeStatus =
  "succeeded" | "running" | "waiting" | "failed" | "pending";

export function nodeTitle(node: Pick<WorkflowNode, "id">) {
  return node.id.replaceAll("_", " ");
}

export function humanize(value: string) {
  return value
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .replaceAll(/[_.-]+/g, " ")
    .trim()
    .replace(/^\w/, (character) => character.toUpperCase());
}

export function nodeKindLabel(node: WorkflowNode) {
  if (node.capability === "script") return "Script";
  if (node.capability === "function") return "Function";
  if (node.agentId) return humanize(node.agentId);
  return node.capability === "agent_session" ? "Agent session" : "Agent task";
}

export function statusLabel(status: NodeStatus) {
  if (status === "succeeded") return "Done";
  if (status === "running") return "Running";
  if (status === "waiting") return "Needs review";
  if (status === "failed") return "Failed";
  return "Queued";
}
