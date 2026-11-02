import type { ProcessDefinition } from "../processes/api";
import type { TaskProposal } from "./api";

function processSteps(process?: ProcessDefinition) {
  return (process?.graph?.nodes ?? [])
    .map((node) => node.id)
    .filter((id) => !id.startsWith("__"))
    .map((id) => id.replaceAll("_", " "));
}

/** How Phase 1 runs under a proposal: its pinned Workflow, or the planner's choice. */
export function phaseOneText(
  proposal: TaskProposal,
  processes: ProcessDefinition[] = [],
) {
  const process = processes.find((item) => item.id === proposal.processId);
  if (!process)
    return { name: "Planner chooses", detail: "No Workflow pinned" };
  const steps = processSteps(process);
  return {
    name: process.name,
    detail: [
      process.mode === "fixed" ? "Fixed" : "Adaptive",
      steps.length ? steps.join(", ") : null,
    ]
      .filter(Boolean)
      .join(" · "),
  };
}

/** The line a settled Preparation shows once the operator approved its Proposal. */
export function approvedText(
  approved: TaskProposal | null | undefined,
  processes: ProcessDefinition[] = [],
) {
  if (!approved) return "Approved.";
  const process = processes.find((item) => item.id === approved.processId);
  return process
    ? `Approved. Phase 1 runs on ${process.name}.`
    : "Approved. The planner chooses how Phase 1 runs.";
}
