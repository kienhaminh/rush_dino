import { useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { NativeSelect } from "@/components/ui/native-select";
import { ScrollArea } from "@/components/ui/scroll-area";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import type { Agent } from "../agents/api";
import type { Project } from "../projects/api";
import {
  workflowsApi,
  type WorkflowDetail,
  type WorkflowGraph,
} from "../workflows/api";

export function TaskEditor({
  detail,
  agents,
  projects,
  onClose,
  onSaved,
}: {
  detail?: WorkflowDetail;
  agents: Agent[];
  projects: Project[];
  onClose: () => void;
  onSaved: () => Promise<void>;
}) {
  const [title, setTitle] = useState(detail?.graph.objective ?? "");
  const [instructions, setInstructions] = useState(
    detail?.graph.nodes[0]?.instructions ?? "",
  );
  const [criteria, setCriteria] = useState(
    detail?.graph.criteria.join("\n") ?? "",
  );
  const [projectId, setProject] = useState(
    detail?.projectId ?? projects.find((p) => p.path)?.id ?? "",
  );
  const [agentId, setAgent] = useState(
    detail?.graph.nodes[0]?.agentId ?? agents[0]?.id ?? "",
  );
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  // A network retry of unchanged content retains its identity.
  const identity = useRef({ payload: "", commandId: crypto.randomUUID() });
  async function save() {
    setBusy(true);
    setError("");
    const source = detail?.sourceGraph ?? detail?.graph;
    const node = source?.nodes[0];
    if (detail && (!node || source?.nodes.length !== 1)) {
      setError("Only single-node tasks can be edited here.");
      setBusy(false);
      return;
    }
    const graph: WorkflowGraph =
      source && node
        ? {
            ...source,
            objective: title.trim(),
            criteria: criteria
              .split("\n")
              .map((s) => s.trim())
              .filter(Boolean),
            nodes: [{ ...node, agentId, instructions: instructions.trim() }],
          }
        : {
            schemaVersion: 3,
            objective: title.trim(),
            criteria: criteria
              .split("\n")
              .map((s) => s.trim())
              .filter(Boolean),
            maxConcurrency: 1,
            input: {},
            inputSchema: {
              type: "object",
              properties: {},
              additionalProperties: false,
            },
            edges: [],
            specs: [],
            nodes: [
              {
                id: "task",
                capability: "agent_session",
                agentId,
                instructions: instructions.trim(),
                dependsOn: [],
                inputs: [],
                outputs: [],
                covers: [],
                arguments: {},
                inputSchema: {
                  type: "object",
                  properties: {},
                  additionalProperties: false,
                },
                outputSchema: { type: "string", minLength: 1 },
                timeoutSeconds: 3600,
                maxAttempts: 1,
              },
            ],
          };
    const payload = JSON.stringify({ projectId, graph });
    if (identity.current.payload !== payload)
      identity.current = { payload, commandId: crypto.randomUUID() };
    try {
      if (detail)
        await workflowsApi.command(detail.workflowId, {
          action: "revise",
          commandId: identity.current.commandId,
          expectedVersion: detail.workflowVersion,
          graph,
        });
      else
        await workflowsApi.create({
          commandId: identity.current.commandId,
          expectedVersion: 0,
          projectId,
          graph,
        });
      await onSaved();
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !busy) onClose();
      }}
    >
      <DialogContent
        showCloseButton={false}
        className="flex! h-[min(700px,90dvh)] min-h-0 flex-col overflow-hidden sm:max-w-xl"
      >
        <DialogHeader className="shrink-0">
          <DialogTitle>{detail ? "Edit task draft" : "New task"}</DialogTitle>
        </DialogHeader>
        <form
          className="flex min-h-0 flex-1 flex-col gap-4 overflow-hidden"
          onSubmit={(e) => {
            e.preventDefault();
            void save();
          }}
        >
          <ScrollArea
            className="min-h-0 flex-1"
            viewportProps={{ tabIndex: 0, "aria-label": "Task form" }}
          >
            <div className="space-y-4 p-1">
              <p className="text-sm text-muted-foreground">
                Describe the work, choose an Agent, and save your draft. Start
                it from the board when it is ready.
              </p>
              <label className="block space-y-1">
                Title / objective
                <Input
                  required
                  maxLength={2000}
                  aria-label="Title / objective"
                  value={title}
                  onChange={(e) => setTitle(e.target.value)}
                  disabled={busy}
                />
              </label>
              <label className="block space-y-1">
                Project
                <NativeSelect
                  className="w-full"
                  aria-label="Task Project"
                  required
                  value={projectId}
                  onChange={(e) => setProject(e.target.value)}
                  disabled={!!detail || busy}
                >
                  <option value="">Select Project</option>
                  {projects.map((p) => (
                    <option key={p.id} value={p.id} disabled={!p.path}>
                      {p.name}
                      {!p.path ? " · workspace required" : ""}
                    </option>
                  ))}
                </NativeSelect>
              </label>
              <label className="block space-y-1">
                Agent
                <NativeSelect
                  className="w-full"
                  aria-label="Task Agent"
                  required
                  value={agentId}
                  onChange={(e) => setAgent(e.target.value)}
                  disabled={busy}
                >
                  <option value="">Select Agent</option>
                  {agents.map((a) => (
                    <option key={a.id} value={a.id}>
                      {a.name}
                    </option>
                  ))}
                </NativeSelect>
              </label>
              <label className="block space-y-1">
                Instructions
                <Textarea
                  required
                  aria-label="Instructions"
                  value={instructions}
                  onChange={(e) => setInstructions(e.target.value)}
                  disabled={busy}
                />
              </label>
              <label className="block space-y-1">
                Acceptance criteria (one per line)
                <Textarea
                  required
                  aria-label="Acceptance criteria"
                  value={criteria}
                  onChange={(e) => setCriteria(e.target.value)}
                  disabled={busy}
                />
              </label>
              <p className="text-xs text-muted-foreground">
                The Project stays fixed after creation. You can change the Agent
                and instructions while this task is a draft.
              </p>
              {error && (
                <p role="alert" className="text-destructive">
                  {error}
                </p>
              )}
            </div>
          </ScrollArea>
          <footer className="flex shrink-0 justify-end gap-2 border-t pt-3">
            <Button
              type="button"
              variant="outline"
              disabled={busy}
              onClick={onClose}
            >
              Cancel
            </Button>
            <Button
              type="submit"
              disabled={
                busy ||
                !projectId ||
                !agentId ||
                !title.trim() ||
                !instructions.trim() ||
                !criteria.trim()
              }
            >
              {busy ? "Saving…" : "Save draft"}
            </Button>
          </footer>
        </form>
      </DialogContent>
    </Dialog>
  );
}
