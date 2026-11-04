import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { processesApi, processKeys, type ProcessDefinition } from "./api";

export function workflowPath(process: Pick<ProcessDefinition, "id">) {
  return `/workflows/library/${encodeURIComponent(process.id)}`;
}

/** The one state worth a badge: it asks the operator to act. */
export function attentionLabel(process: ProcessDefinition) {
  if (process.reviewState === "draft") return "Draft";
  if (!process.enabled) return "Disabled";
  return null;
}

export function plural(count: number, one: string, many = `${one}s`) {
  return `${count} ${count === 1 ? one : many}`;
}

/** Approves a Workflow version and refreshes the catalog. */
export function useApproveWorkflow() {
  const client = useQueryClient();
  const [approvingId, setApprovingId] = useState("");
  const [approvalError, setApprovalError] = useState<unknown>(null);
  async function approve(process: ProcessDefinition) {
    setApprovingId(process.id);
    setApprovalError(null);
    try {
      await processesApi.approve(process.id, process.version);
      await client.invalidateQueries({ queryKey: processKeys.all });
    } catch (failure) {
      setApprovalError(failure);
    } finally {
      setApprovingId("");
    }
  }
  return { approve, approvingId, approvalError };
}
