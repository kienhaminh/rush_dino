import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Plus, Trash2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Textarea } from "@/components/ui/textarea";
import { ScrollArea } from "@/components/ui/scroll-area";
import { Spinner } from "@/components/ui/spinner";
import {
  Field,
  FieldContent,
  FieldDescription,
  FieldError,
  FieldGroup,
  FieldLabel,
  FieldLegend,
  FieldSet,
} from "@/components/ui/field";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  processesApi,
  processKeys,
  type ProcessDefinition,
  type ProcessMode,
} from "./api";
import type {
  WorkflowGraph,
  WorkflowNode,
  WorkflowValidator,
} from "../workflows/api";
import { WorkflowRuns } from "./WorkflowRuns";

function parseLines(value: string) {
  return value
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
}

function byteLength(value: string) {
  return new TextEncoder().encode(value).length;
}

const workflowModeOptions: { value: ProcessMode; label: string }[] = [
  { value: "fixed", label: "Fixed script workflow" },
  { value: "adaptive", label: "Adaptive script workflow" },
];

type ScriptStepForm = {
  name: string;
  instructions: string;
  source: string;
  dependsOn: number[];
  inputs: string;
  outputs: string;
  originalInputSchema?: unknown;
  originalOutputSchema?: unknown;
  originalInputFields?: string;
  originalOutputFields?: string;
  validatorCriteria: string;
  validatorSource: string;
  originalNode?: WorkflowNode;
};

type TypedField = {
  name: string;
  type: "string" | "number" | "integer" | "boolean" | "object" | "array";
  itemType?: "string" | "number" | "integer" | "boolean";
};

function nodeId(value: string) {
  const normalized = value
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_-]+/g, "_")
    .replace(/^[_-]+|[_-]+$/g, "");
  return /^[a-z]/.test(normalized) ? normalized : `step_${normalized}`;
}

function schemaFieldText(schema: unknown) {
  if (!schema || typeof schema !== "object") return "";
  const properties = (schema as { properties?: Record<string, unknown> })
    .properties;
  if (!properties || typeof properties !== "object") return "";
  return Object.entries(properties)
    .map(([name, field]) => {
      const type =
        field && typeof field === "object" && "type" in field
          ? String((field as { type: unknown }).type)
          : "string";
      if (type === "array") {
        const items =
          field && typeof field === "object" && "items" in field
            ? (field as { items?: { type?: unknown } }).items?.type
            : null;
        return `${name}:array<${typeof items === "string" ? items : "string"}>`;
      }
      return `${name}:${type}`;
    })
    .join("\n");
}

function parseTypedFields(value: string): {
  fields: TypedField[];
  valid: boolean;
} {
  const lines = parseLines(value);
  const fields: TypedField[] = [];
  const names = new Set<string>();
  for (const line of lines) {
    const match =
      /^([A-Za-z][A-Za-z0-9_]{0,63})(?::(string|number|integer|boolean|object|array(?:<(?:string|number|integer|boolean)>)?))?$/.exec(
        line,
      );
    const name = match?.[1];
    if (!match || !name || names.has(name)) return { fields, valid: false };
    const fieldType = match[2];
    names.add(name);
    fields.push({
      name,
      type: (fieldType?.startsWith("array")
        ? "array"
        : (fieldType ?? "string")) as TypedField["type"],
      ...(fieldType?.startsWith("array<")
        ? { itemType: fieldType.slice(6, -1) as TypedField["itemType"] }
        : {}),
    });
  }
  return { fields, valid: true };
}

function objectSchema(fields: TypedField[]) {
  return {
    type: "object",
    properties: Object.fromEntries(
      fields.map((field) => [
        field.name,
        {
          type: field.type,
          ...(field.type === "array"
            ? { items: { type: field.itemType ?? "string" } }
            : field.type === "object"
              ? { properties: {}, required: [], additionalProperties: false }
              : {}),
        },
      ]),
    ),
    required: fields.map((field) => field.name),
    additionalProperties: false,
  };
}

function draftFromNode(
  node: WorkflowNode,
  allNodes: WorkflowNode[],
): ScriptStepForm {
  const inputs = schemaFieldText(node.inputSchema);
  const outputs = schemaFieldText(node.outputSchema);
  return {
    name: node.id,
    instructions: node.instructions,
    source: node.script?.source ?? "",
    dependsOn: node.dependsOn
      .map((id) => allNodes.findIndex((candidate) => candidate.id === id))
      .filter((index) => index >= 0),
    inputs,
    outputs,
    originalInputSchema: node.inputSchema,
    originalOutputSchema: node.outputSchema,
    originalInputFields: inputs,
    originalOutputFields: outputs,
    validatorCriteria: node.validator?.criteria.join("\n") ?? "",
    validatorSource: node.validator?.source ?? "",
    originalNode: node,
  };
}

function emptyStep(name = "New step"): ScriptStepForm {
  return {
    name,
    instructions: "",
    source: "",
    dependsOn: [],
    inputs: "",
    outputs: "result:string",
    validatorCriteria: "The step returns its required output.",
    validatorSource: defaultNodeValidator,
  };
}

const defaultNodeValidator = `const entries = Object.entries(input.inputs.outputs ?? {});
const [nodeId, output] = entries[0] ?? [];
const passed = typeof output === "string" && output.length > 0;
return {
  passed,
  summary: passed ? "The step returned output." : "No step output was found.",
  criteria: input.criteria.map((criterion) => ({
    criterion,
    passed,
    evidence: passed ? [{ nodeId, quote: output }] : [],
  })),
};`;

const defaultWorkflowValidator = `const outputs = input.inputs.outputs ?? {};
const entries = Object.entries(outputs);
const passed = entries.length > 0 && entries.every(([, output]) => typeof output === "string" && output.length > 0);
const evidence = entries[0];
return {
  passed,
  summary: passed ? "Every required script returned output." : "One or more required scripts returned no output.",
  criteria: input.criteria.map((criterion) => ({
    criterion,
    passed,
    evidence: passed && evidence ? [{ nodeId: evidence[0], quote: evidence[1] }] : [],
  })),
};`;

function buildScriptGraph({
  objective,
  criteria,
  steps,
  validatorSource,
}: {
  objective: string;
  criteria: string[];
  steps: ScriptStepForm[];
  validatorSource: string;
}): WorkflowGraph {
  const ids = steps.map((step) => nodeId(step.name));
  const inputsByStep = steps.map((step) =>
    parseTypedFields(step.inputs).fields.map((field) => field.name),
  );
  const outputsByStep = steps.map((step) =>
    parseTypedFields(step.outputs).fields.map((field) => field.name),
  );
  const nodes = steps.map((step) => {
    const inputs = parseTypedFields(step.inputs).fields;
    const outputs = parseTypedFields(step.outputs).fields;
    const id = nodeId(step.name);
    const dependsOn = step.dependsOn.flatMap((dependency) => {
      const dependencyId = ids[dependency];
      return dependencyId ? [dependencyId] : [];
    });
    return {
      id,
      capability: "script" as const,
      instructions: step.instructions.trim(),
      dependsOn,
      inputs: [],
      outputs: [],
      timeoutSeconds: 300,
      maxAttempts: 1,
      covers: [],
      script: { source: step.source.trim() },
      validator: {
        source: step.validatorSource.trim(),
        criteria: parseLines(step.validatorCriteria),
      },
      inputSchema:
        step.originalInputSchema !== undefined &&
        step.inputs === step.originalInputFields
          ? (step.originalInputSchema as Record<string, unknown>)
          : objectSchema(inputs),
      outputSchema:
        step.originalOutputSchema !== undefined &&
        step.outputs === step.originalOutputFields
          ? (step.originalOutputSchema as Record<string, unknown>)
          : objectSchema(outputs),
      arguments: {},
    };
  });
  const edges = nodes.flatMap((node, nodeIndex) => {
    const predecessors = node.dependsOn.length ? node.dependsOn : ["__input"];
    return predecessors.map((from) => {
      const producerIndex = ids.indexOf(from);
      const outputNames = new Set(
        producerIndex < 0 ? [] : (outputsByStep[producerIndex] ?? []),
      );
      return {
        from,
        to: node.id,
        mappings: (inputsByStep[nodeIndex] ?? [])
          .filter((name) => outputNames.has(name))
          .map((name) => ({ fromPointer: `/${name}`, toPointer: `/${name}` })),
      };
    });
  });
  const validator: WorkflowValidator = {
    source: validatorSource.trim(),
    criteria,
  };
  return {
    schemaVersion: 4,
    objective,
    criteria,
    nodes,
    maxConcurrency: 4,
    input: {},
    inputSchema: objectSchema([]),
    edges,
    validator,
  };
}

function sameLines(left: string[], right: string[]) {
  return (
    left.length === right.length &&
    left.every((line, index) => line === right[index])
  );
}

function preservesNodeEdges(step: ScriptStepForm, steps: ScriptStepForm[]) {
  const stored = step.originalNode;
  return (
    !!stored &&
    nodeId(step.name) === stored.id &&
    sameLines(
      step.dependsOn.map((dependency) => nodeId(steps[dependency]?.name ?? "")),
      stored.dependsOn,
    ) &&
    step.inputs === step.originalInputFields &&
    step.dependsOn.every((dependency) => {
      const producer = steps[dependency];
      return (
        !!producer?.originalNode &&
        producer.outputs === producer.originalOutputFields
      );
    })
  );
}

/**
 * Applies form edits to the stored graph. Settings the form does not show
 * (concurrency, limits, input, arguments, edge mappings) stay as stored
 * unless the fields they derive from were edited.
 */
function patchScriptGraph(
  original: WorkflowGraph,
  edited: WorkflowGraph,
  steps: ScriptStepForm[],
  edits: { purpose: boolean; criteria: boolean; validator: boolean },
): WorkflowGraph {
  const originalIds = new Set(original.nodes.map((node) => node.id));
  const keptNodes = new Set<string>();
  const nodes = edited.nodes.map((node, index) => {
    const step = steps[index];
    const stored = step?.originalNode;
    if (!step || !stored || node.id !== stored.id) return node;
    const unchanged = preservesNodeEdges(step, steps);
    if (unchanged) keptNodes.add(node.id);
    const validatorCriteria = parseLines(step.validatorCriteria);
    return {
      ...stored,
      instructions:
        step.instructions === stored.instructions
          ? stored.instructions
          : node.instructions,
      dependsOn: node.dependsOn,
      script:
        step.source === (stored.script?.source ?? "")
          ? stored.script
          : node.script,
      validator:
        stored.validator &&
        step.validatorSource === stored.validator.source &&
        sameLines(validatorCriteria, stored.validator.criteria)
          ? stored.validator
          : node.validator,
      inputSchema: node.inputSchema,
      outputSchema: node.outputSchema,
    };
  });
  const ids = new Set(nodes.map((node) => node.id));
  const edges = [
    ...original.edges.filter(
      (edge) =>
        keptNodes.has(edge.to) &&
        (edge.from === "__input" || ids.has(edge.from)),
    ),
    ...edited.edges.filter((edge) => !keptNodes.has(edge.to)),
  ];
  const structureUnchanged =
    nodes.length === original.nodes.length &&
    nodes.every((node) => originalIds.has(node.id) && keptNodes.has(node.id));
  return {
    ...original,
    objective: edits.purpose ? edited.objective : original.objective,
    criteria: edits.criteria ? edited.criteria : original.criteria,
    validator:
      edits.criteria || edits.validator || !original.validator
        ? edited.validator
        : original.validator,
    nodes,
    edges: structureUnchanged ? original.edges : edges,
  };
}

function displayMode(process: ProcessDefinition) {
  if (process.mode === "fixed") return "Fixed scripts";
  if (process.mode === "adaptive") return "Adaptive scripts";
  return "Guided · legacy";
}

export function ProcessesPage() {
  const client = useQueryClient();
  const [editing, setEditing] = useState<ProcessDefinition | "new" | null>(
    null,
  );
  const [approvingId, setApprovingId] = useState("");
  const [approvalError, setApprovalError] = useState("");
  const processes = useQuery({
    queryKey: processKeys.all,
    queryFn: ({ signal }) => processesApi.list(signal),
  });

  async function approve(process: ProcessDefinition) {
    setApprovingId(process.id);
    setApprovalError("");
    try {
      await processesApi.approve(process.id, process.version);
      await client.invalidateQueries({ queryKey: processKeys.all });
    } catch (failure) {
      setApprovalError(
        failure instanceof Error ? failure.message : String(failure),
      );
    } finally {
      setApprovingId("");
    }
  }

  return (
    <section
      className="flex min-h-0 min-w-0 flex-1 flex-col"
      aria-label="Workflows"
    >
      <ScrollArea
        className="min-h-0 flex-1"
        viewportProps={{ tabIndex: 0, "aria-label": "Workflows" }}
      >
        <div className="mx-auto flex w-full max-w-5xl flex-col gap-4 p-4 md:p-6">
          <div className="flex items-center gap-3">
            <span aria-live="polite" className="text-xs text-muted-foreground">
              {processes.data
                ? `${processes.data.items.length} ${processes.data.items.length === 1 ? "Workflow" : "Workflows"}`
                : ""}
            </span>
            <Button className="ml-auto" onClick={() => setEditing("new")}>
              New Workflow
            </Button>
          </div>
          {processes.isPending ? (
            <div
              className="flex items-center gap-2 py-6 text-sm text-muted-foreground"
              role="status"
            >
              <Spinner /> Loading Workflows…
            </div>
          ) : null}
          {processes.error ? (
            <div
              role="alert"
              className="flex flex-wrap items-center gap-3 rounded-lg border border-destructive/40 bg-destructive/5 p-4 text-sm"
            >
              <span>Unable to load Workflows.</span>
              <Button
                variant="outline"
                size="sm"
                disabled={processes.isFetching}
                onClick={() => void processes.refetch()}
              >
                {processes.isFetching ? (
                  <Spinner data-icon="inline-start" />
                ) : null}
                Retry
              </Button>
            </div>
          ) : null}
          {!processes.isPending &&
          !processes.error &&
          processes.data?.items.length === 0 ? (
            <div className="rounded-lg border border-dashed p-6 text-center">
              <h2 className="font-medium">No Workflows yet</h2>
              <p className="mt-1 text-sm text-muted-foreground">
                Create a reusable Workflow for a Task.
              </p>
              <Button className="mt-4" onClick={() => setEditing("new")}>
                Create a Workflow
              </Button>
            </div>
          ) : null}
          <div className="grid min-w-0 gap-4 lg:grid-cols-2">
            {processes.data?.items.map((process) => (
              <article
                key={process.id}
                className="min-w-0 space-y-4 rounded-lg border bg-card p-4 [overflow-wrap:anywhere]"
              >
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div className="min-w-0">
                    <h2 className="font-semibold">{process.name}</h2>
                    <p className="mt-1 text-sm text-muted-foreground">
                      {process.purpose}
                    </p>
                  </div>
                  <div className="flex shrink-0 items-center gap-2">
                    <Badge variant="outline">{displayMode(process)}</Badge>
                    {process.mode ? (
                      <Badge
                        variant={
                          process.reviewState === "approved"
                            ? "secondary"
                            : "outline"
                        }
                      >
                        {process.reviewState === "approved"
                          ? "Approved"
                          : "Draft"}
                      </Badge>
                    ) : null}
                    <Badge variant={process.enabled ? "secondary" : "outline"}>
                      {process.enabled ? "Enabled" : "Disabled"}
                    </Badge>
                    {process.mode && process.reviewState === "draft" ? (
                      <Button
                        size="sm"
                        disabled={approvingId === process.id}
                        onClick={() => void approve(process)}
                      >
                        {approvingId === process.id
                          ? "Approving…"
                          : "Approve version"}
                      </Button>
                    ) : null}
                    {process.enabled &&
                    process.mode &&
                    process.reviewState === "approved" ? (
                      <Button
                        size="sm"
                        variant="outline"
                        nativeButton={false}
                        render={
                          <Link
                            to={`/inbox?workflow=${encodeURIComponent(process.id)}`}
                          />
                        }
                      >
                        Use in task
                      </Button>
                    ) : null}
                    <Button
                      size="sm"
                      variant="outline"
                      aria-label={`Edit ${process.name}`}
                      onClick={() => setEditing(process)}
                    >
                      Edit
                    </Button>
                  </div>
                </div>
                <section className="space-y-1">
                  <h3 className="text-sm font-medium">Instructions</h3>
                  <p className="whitespace-pre-wrap text-sm text-muted-foreground">
                    {process.instructions}
                  </p>
                </section>
                {process.graph?.nodes.length ? (
                  <section className="space-y-2 border-t pt-3">
                    <h3 className="text-sm font-medium">Workflow steps</h3>
                    <ol className="space-y-2">
                      {process.graph.nodes.map((node, index) => (
                        <li
                          key={node.id}
                          className="rounded-lg border bg-muted/20 p-3"
                        >
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="text-xs text-muted-foreground">
                              {index + 1}.
                            </span>
                            <h4 className="font-medium">
                              {node.id.replaceAll("_", " ")}
                            </h4>
                            <Badge variant="outline">
                              {node.capability
                                .replaceAll("_", " ")
                                .replace(/^./, (letter) =>
                                  letter.toUpperCase(),
                                )}
                            </Badge>
                          </div>
                          <p className="mt-1 whitespace-pre-wrap text-sm text-muted-foreground">
                            {node.instructions}
                          </p>
                          <dl className="mt-2 grid gap-2 text-xs sm:grid-cols-2">
                            <div>
                              <dt className="font-medium text-muted-foreground">
                                Depends on
                              </dt>
                              <dd>
                                {node.dependsOn.length
                                  ? node.dependsOn
                                      .map((id) => id.replaceAll("_", " "))
                                      .join(", ")
                                  : "Task input"}
                              </dd>
                            </div>
                            <div>
                              <dt className="font-medium text-muted-foreground">
                                Inputs → outputs
                              </dt>
                              <dd>
                                {schemaFieldText(node.inputSchema) || "None"} →{" "}
                                {schemaFieldText(node.outputSchema) || "None"}
                              </dd>
                            </div>
                          </dl>
                          {node.validator?.criteria.length ? (
                            <ul className="mt-2 list-disc pl-5 text-xs text-muted-foreground">
                              {node.validator.criteria.map((criterion) => (
                                <li key={criterion}>{criterion}</li>
                              ))}
                            </ul>
                          ) : null}
                        </li>
                      ))}
                    </ol>
                    <section className="rounded-lg bg-muted/30 p-3">
                      <h4 className="text-sm font-medium">
                        Workflow validator
                      </h4>
                      <ul className="mt-1 list-disc pl-5 text-sm text-muted-foreground">
                        {(
                          process.graph.validator?.criteria ??
                          process.completionCriteria
                        ).map((criterion) => (
                          <li key={criterion}>{criterion}</li>
                        ))}
                      </ul>
                    </section>
                  </section>
                ) : null}
                <section className="space-y-1">
                  <h3 className="text-sm font-medium">Completion criteria</h3>
                  {process.completionCriteria.length ? (
                    <ul className="list-disc space-y-1 pl-5 text-sm text-muted-foreground">
                      {process.completionCriteria.map((criterion, index) => (
                        <li key={`${index}-${criterion}`}>{criterion}</li>
                      ))}
                    </ul>
                  ) : (
                    <p className="text-sm text-muted-foreground">
                      No completion criteria.
                    </p>
                  )}
                </section>
                <p className="text-xs text-muted-foreground">
                  Up to {process.maxNodes}{" "}
                  {process.maxNodes === 1 ? "step" : "steps"} per batch ·
                  Version {process.version}
                </p>
              </article>
            ))}
          </div>
          {approvalError ? (
            <p role="alert" className="text-sm text-destructive">
              {approvalError}
            </p>
          ) : null}
          <WorkflowRuns />
        </div>
      </ScrollArea>
      {editing ? (
        <ProcessEditor
          process={editing === "new" ? undefined : editing}
          onClose={() => setEditing(null)}
          onSaved={async () => {
            setEditing(null);
            await client.invalidateQueries({ queryKey: processKeys.all });
          }}
        />
      ) : null}
    </section>
  );
}

function ProcessEditor({
  process,
  onClose,
  onSaved,
}: {
  process?: ProcessDefinition;
  onClose: () => void;
  onSaved: () => Promise<void>;
}) {
  const [name, setName] = useState(process?.name ?? "");
  const [purpose, setPurpose] = useState(process?.purpose ?? "");
  const [instructions, setInstructions] = useState(process?.instructions ?? "");
  const [mode, setMode] = useState<ProcessMode | null>(
    process ? (process.mode ?? null) : "fixed",
  );
  const [criteria, setCriteria] = useState(
    process?.completionCriteria.join("\n") ?? "",
  );
  const [validatorSource, setValidatorSource] = useState(
    process?.graph?.validator?.source ??
      process?.validator?.source ??
      (process && !process.mode ? "" : defaultWorkflowValidator),
  );
  const [steps, setSteps] = useState<ScriptStepForm[]>(() => {
    const graphNodes = process?.graph?.nodes ?? [];
    return graphNodes.length
      ? graphNodes.map((node) => draftFromNode(node, graphNodes))
      : [emptyStep("prepare_result")];
  });
  const [includeInitialScripts, setIncludeInitialScripts] = useState(
    Boolean(process?.graph?.nodes.length),
  );
  const [enabled, setEnabled] = useState(process?.enabled ?? true);
  const [maxNodes, setMaxNodes] = useState(String(process?.maxNodes ?? 4));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const parsedMaxNodes = Number(maxNodes);
  const validMaxNodes =
    Number.isInteger(parsedMaxNodes) &&
    parsedMaxNodes >= 1 &&
    parsedMaxNodes <= 8;
  const parsedCriteria = parseLines(criteria);
  const nameValid = name.trim().length > 0 && byteLength(name.trim()) <= 128;
  const purposeValid =
    purpose.trim().length > 0 && byteLength(purpose.trim()) <= 4096;
  const instructionsValid =
    instructions.trim().length > 0 && byteLength(instructions.trim()) <= 8192;
  const criteriaBytes = parsedCriteria.reduce(
    (total, criterion) => total + byteLength(criterion),
    0,
  );
  const criteriaValid =
    parsedCriteria.length >= 1 &&
    parsedCriteria.length <= 32 &&
    parsedCriteria.every((criterion) => byteLength(criterion) <= 4096) &&
    criteriaBytes <= 32768;
  const criteriaHint =
    parsedCriteria.length === 0
      ? "One observable completion condition per line, up to 32."
      : parsedCriteria.length > 32
        ? "Add no more than 32 completion criteria."
        : parsedCriteria.some((criterion) => byteLength(criterion) > 4096)
          ? "This criterion is too long; shorten it."
          : criteriaBytes > 32768
            ? "Workflow criteria are too long; shorten or remove some."
            : "One observable completion condition per line, up to 32.";
  const legacyGraph = process && !process.mode ? process.graph : null;
  const legacyGraphEditable =
    !legacyGraph ||
    (legacyGraph.schemaVersion === 4 && legacyGraph.nodes.length > 0);
  const scriptMode = mode !== null;
  const hasInitialScripts = mode === "fixed" || includeInitialScripts;
  const visibleSteps = hasInitialScripts ? steps : [];
  const stepIds = visibleSteps.map((step) => nodeId(step.name));
  const incompatibleSteps = legacyGraph
    ? visibleSteps.filter((step) => {
        const stored = step.originalNode;
        return (
          stored && (stored.maxAttempts > 2 || stored.timeoutSeconds > 3600)
        );
      })
    : [];
  const stepsValid =
    visibleSteps.length >= 1 &&
    visibleSteps.length <= parsedMaxNodes &&
    new Set(stepIds).size === stepIds.length &&
    visibleSteps.every((step, index) => {
      const stepId = stepIds[index] ?? "";
      const inputFields = parseTypedFields(step.inputs);
      const outputFields = parseTypedFields(step.outputs);
      const dependencyOutputs = step.dependsOn.flatMap(
        (dependency) =>
          parseTypedFields(visibleSteps[dependency]?.outputs ?? "").fields,
      );
      const canMapInputs =
        (legacyGraph && preservesNodeEdges(step, visibleSteps)) ||
        (inputFields.fields.length === 0
          ? true
          : step.dependsOn.length > 0 &&
            inputFields.fields.every(
              (field) =>
                dependencyOutputs.filter((output) => output.name === field.name)
                  .length === 1,
            ));
      return (
        step.name.trim().length > 0 &&
        stepId !== "step_" &&
        stepId.length <= 64 &&
        step.instructions.trim().length > 0 &&
        byteLength(step.instructions.trim()) <= 8192 &&
        step.source.trim().length > 0 &&
        byteLength(step.source) <= 8192 &&
        inputFields.valid &&
        outputFields.valid &&
        outputFields.fields.length > 0 &&
        canMapInputs &&
        parseLines(step.validatorCriteria).length > 0 &&
        parseLines(step.validatorCriteria).length <= 32 &&
        step.validatorSource.trim().length > 0 &&
        byteLength(step.validatorSource) <= 8192
      );
    });
  const validatorSourceValid =
    validatorSource.trim().length > 0 && byteLength(validatorSource) <= 8192;
  const scriptValid =
    validatorSourceValid &&
    (mode === "adaptive" && !includeInitialScripts ? true : stepsValid);
  const formValid =
    nameValid &&
    purposeValid &&
    instructionsValid &&
    criteriaValid &&
    validMaxNodes &&
    legacyGraphEditable &&
    incompatibleSteps.length === 0 &&
    scriptMode &&
    scriptValid;

  function updateStep(index: number, update: Partial<ScriptStepForm>) {
    setSteps((current) =>
      current.map((step, itemIndex) =>
        itemIndex === index ? { ...step, ...update } : step,
      ),
    );
  }

  async function save() {
    if (!formValid || !mode) return;
    setBusy(true);
    setError("");
    try {
      const edited =
        scriptMode && hasInitialScripts
          ? buildScriptGraph({
              objective: purpose.trim(),
              criteria: parsedCriteria,
              steps: visibleSteps,
              validatorSource,
            })
          : null;
      const stored = process?.graph;
      const graph =
        edited && process && stored?.schemaVersion === 4
          ? patchScriptGraph(stored, edited, visibleSteps, {
              purpose: purpose !== process.purpose,
              criteria: !sameLines(parsedCriteria, process.completionCriteria),
              validator: validatorSource !== (stored.validator?.source ?? ""),
            })
          : edited;
      const body = {
        name: name.trim(),
        purpose: purpose.trim(),
        instructions: instructions.trim(),
        completionCriteria: parsedCriteria,
        enabled,
        maxNodes: parsedMaxNodes,
        mode,
        graph,
        validator: { source: validatorSource.trim(), criteria: parsedCriteria },
        expectedVersion: process?.version ?? 0,
      };
      if (process) await processesApi.update(process.id, body);
      else await processesApi.create(body);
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
        className="flex! h-[min(800px,92dvh)] min-h-0 flex-col overflow-hidden sm:max-w-3xl"
      >
        <DialogHeader className="shrink-0">
          <DialogTitle>
            {process ? "Edit Workflow" : "New Workflow"}
          </DialogTitle>
        </DialogHeader>
        <form
          className="flex min-h-0 flex-1 flex-col gap-3 overflow-hidden"
          onSubmit={(event) => {
            event.preventDefault();
            void save();
          }}
        >
          <ScrollArea
            className="min-h-0 flex-1"
            viewportProps={{ tabIndex: 0, "aria-label": "Workflow form" }}
          >
            <div className="flex flex-col gap-4 p-1">
              <p className="text-sm text-muted-foreground">
                A Task uses one Workflow. Fixed runs follow the saved script
                plan; adaptive workflows can add script batches as evidence
                changes. Draft versions need approval before use.
              </p>
              <FieldGroup spacing="comfortable">
                <Field>
                  <FieldLabel htmlFor="workflow-mode">Workflow mode</FieldLabel>
                  <Select
                    items={workflowModeOptions}
                    value={mode ?? ""}
                    onValueChange={(value) => {
                      const next = workflowModeOptions.find(
                        (option) => option.value === value,
                      )?.value;
                      if (next) {
                        setMode(next);
                        if (next === "adaptive" && !process?.graph) {
                          setIncludeInitialScripts(false);
                        }
                      }
                    }}
                    disabled={busy}
                  >
                    <SelectTrigger
                      id="workflow-mode"
                      className="w-full max-w-full"
                      aria-describedby="workflow-mode-help"
                    >
                      <SelectValue placeholder="Choose a workflow mode" />
                    </SelectTrigger>
                    <SelectContent align="start" alignItemWithTrigger={false}>
                      <SelectGroup>
                        {workflowModeOptions.map((option) => (
                          <SelectItem key={option.value} value={option.value}>
                            {option.label}
                          </SelectItem>
                        ))}
                      </SelectGroup>
                    </SelectContent>
                  </Select>
                  <FieldDescription size="sm" id="workflow-mode-help">
                    {process && !process.mode
                      ? "This legacy Guided Workflow must be converted before it can be saved. Choose a mode and provide a validator; its existing details are retained."
                      : "Fixed keeps this exact plan. Adaptive can add validated batches."}
                  </FieldDescription>
                </Field>
                {legacyGraph && !legacyGraphEditable ? (
                  <p role="alert" className="text-sm text-destructive">
                    This legacy graph cannot be converted in this editor without
                    losing its contents. Its saved definition remains unchanged.
                  </p>
                ) : null}
                {incompatibleSteps.length > 0 ? (
                  <p role="alert" className="text-sm text-destructive">
                    Cannot convert{" "}
                    {incompatibleSteps.map((step) => step.name).join(", ")}:
                    Task execution allows at most 2 attempts and a 3600 second
                    timeout per step. Update these limits outside this editor
                    before conversion.
                  </p>
                ) : null}
                <Field
                  data-invalid={
                    (!nameValid && Boolean(name.trim())) || undefined
                  }
                >
                  <FieldLabel htmlFor="workflow-name">Name</FieldLabel>
                  <Input
                    id="workflow-name"
                    required
                    maxLength={128}
                    aria-invalid={
                      (!nameValid && Boolean(name.trim())) || undefined
                    }
                    aria-describedby="workflow-name-help"
                    value={name}
                    onChange={(event) => setName(event.target.value)}
                    disabled={busy}
                  />
                  {nameValid || !name.trim() ? (
                    <FieldDescription size="sm" id="workflow-name-help">
                      Use a concise Workflow name.
                    </FieldDescription>
                  ) : (
                    <FieldError id="workflow-name-help">
                      Name is too long; shorten it.
                    </FieldError>
                  )}
                </Field>
                <Field
                  data-invalid={
                    (!purposeValid && Boolean(purpose.trim())) || undefined
                  }
                >
                  <FieldLabel htmlFor="workflow-purpose">Purpose</FieldLabel>
                  <Textarea
                    id="workflow-purpose"
                    required
                    maxLength={4096}
                    rows={2}
                    aria-invalid={
                      (!purposeValid && Boolean(purpose.trim())) || undefined
                    }
                    aria-describedby="workflow-purpose-help"
                    value={purpose}
                    onChange={(event) => setPurpose(event.target.value)}
                    disabled={busy}
                  />
                  {purposeValid || !purpose.trim() ? (
                    <FieldDescription size="sm" id="workflow-purpose-help">
                      Explain what this Workflow is for.
                    </FieldDescription>
                  ) : (
                    <FieldError id="workflow-purpose-help">
                      Purpose is too long; shorten it.
                    </FieldError>
                  )}
                </Field>
                <Field
                  data-invalid={
                    (!instructionsValid && Boolean(instructions.trim())) ||
                    undefined
                  }
                >
                  <FieldLabel htmlFor="workflow-instructions">
                    Instructions
                  </FieldLabel>
                  <Textarea
                    id="workflow-instructions"
                    required
                    maxLength={8192}
                    rows={6}
                    aria-invalid={
                      (!instructionsValid && Boolean(instructions.trim())) ||
                      undefined
                    }
                    aria-describedby="workflow-instructions-help"
                    value={instructions}
                    onChange={(event) => setInstructions(event.target.value)}
                    disabled={busy}
                  />
                  {instructionsValid || !instructions.trim() ? (
                    <FieldDescription size="sm" id="workflow-instructions-help">
                      Describe the guidance for the Task.
                    </FieldDescription>
                  ) : (
                    <FieldError id="workflow-instructions-help">
                      Instructions are too long; shorten them.
                    </FieldError>
                  )}
                </Field>
                <Field data-invalid={!criteriaValid || undefined}>
                  <FieldLabel htmlFor="workflow-criteria">
                    Completion criteria{" "}
                    <span className="font-normal text-muted-foreground">
                      (one per line)
                    </span>
                  </FieldLabel>
                  <Textarea
                    id="workflow-criteria"
                    required
                    rows={4}
                    aria-invalid={!criteriaValid || undefined}
                    aria-describedby="workflow-criteria-help"
                    value={criteria}
                    onChange={(event) => setCriteria(event.target.value)}
                    disabled={busy}
                  />
                  {criteriaValid ? (
                    <FieldDescription size="sm" id="workflow-criteria-help">
                      {criteriaHint}
                    </FieldDescription>
                  ) : (
                    <FieldError id="workflow-criteria-help">
                      {criteriaHint}
                    </FieldError>
                  )}
                </Field>
                <Field>
                  <FieldLabel htmlFor="workflow-max-steps">
                    Maximum steps per batch
                  </FieldLabel>
                  <Input
                    id="workflow-max-steps"
                    required
                    type="number"
                    min={1}
                    max={8}
                    step={1}
                    value={maxNodes}
                    onChange={(event) => setMaxNodes(event.target.value)}
                    disabled={busy}
                  />
                  <FieldDescription size="sm" id="workflow-max-steps-help">
                    Choose from 1 to 8 script steps per batch. Adaptive
                    Workflows may run multiple batches.
                  </FieldDescription>
                </Field>
              </FieldGroup>
              {scriptMode ? (
                <div className="space-y-4 rounded-lg border p-4">
                  <div>
                    <h3 className="font-medium">Workflow validator</h3>
                    <p className="mt-1 text-xs text-muted-foreground">
                      It receives the required criteria and the accepted outputs
                      from this Workflow. Its report decides whether the Task
                      meets the criteria.
                    </p>
                  </div>
                  <FieldGroup spacing="comfortable">
                    <Field>
                      <FieldLabel htmlFor="workflow-validator-source">
                        Workflow validator script
                      </FieldLabel>
                      <Textarea
                        id="workflow-validator-source"
                        rows={8}
                        variant="code"
                        aria-describedby="workflow-validator-source-help"
                        value={validatorSource}
                        onChange={(event) =>
                          setValidatorSource(event.target.value)
                        }
                        disabled={busy}
                      />
                      <FieldDescription
                        size="sm"
                        id="workflow-validator-source-help"
                      >
                        Use <code>input.criteria</code> and{" "}
                        <code>input.inputs.outputs</code>. Return a report with
                        a verdict, summary, criterion results and exact evidence
                        quotes.
                      </FieldDescription>
                    </Field>
                    {mode === "adaptive" ? (
                      <Field
                        orientation="horizontal"
                        data-disabled={
                          busy || Boolean(legacyGraph) || undefined
                        }
                      >
                        <Checkbox
                          id="workflow-initial-scripts"
                          className="mt-0.5"
                          checked={includeInitialScripts}
                          onCheckedChange={setIncludeInitialScripts}
                          disabled={busy || Boolean(legacyGraph)}
                        />
                        <FieldContent>
                          <FieldLabel htmlFor="workflow-initial-scripts">
                            Provide a starting script batch
                          </FieldLabel>
                          <FieldDescription size="sm">
                            {legacyGraph
                              ? "The existing graph is retained during conversion."
                              : "Leave this off to let the Task planner propose the first batch."}
                          </FieldDescription>
                        </FieldContent>
                      </Field>
                    ) : null}
                  </FieldGroup>
                  {hasInitialScripts ? (
                    <section className="space-y-3" aria-label="Script steps">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div>
                          <h3 className="font-medium">
                            {mode === "adaptive"
                              ? "Starting scripts"
                              : "Fixed script plan"}
                          </h3>
                          <p className="text-xs text-muted-foreground">
                            Dependencies control what output each script
                            receives.
                          </p>
                        </div>
                        <Button
                          type="button"
                          size="sm"
                          variant="outline"
                          disabled={
                            busy ||
                            steps.length >= parsedMaxNodes ||
                            steps.length >= 8
                          }
                          onClick={() =>
                            setSteps((current) => [
                              ...current,
                              emptyStep(`step_${current.length + 1}`),
                            ])
                          }
                        >
                          <Plus data-icon="inline-start" /> Add script step
                        </Button>
                      </div>
                      {visibleSteps.map((step, index) => (
                        <article
                          key={index}
                          className="space-y-4 rounded-lg border bg-muted/10 p-4"
                        >
                          <div className="flex flex-wrap items-center gap-2">
                            <h4 className="mr-auto font-medium">
                              Step {index + 1}
                            </h4>
                            <code className="rounded-sm bg-muted px-2 py-1 text-xs">
                              {nodeId(step.name) || "step_id"}
                            </code>
                            {steps.length > 1 ? (
                              <Button
                                type="button"
                                variant="ghost"
                                size="icon-sm"
                                aria-label={`Remove step ${index + 1}`}
                                onClick={() =>
                                  setSteps((current) =>
                                    current
                                      .filter(
                                        (_, itemIndex) => itemIndex !== index,
                                      )
                                      .map((item) => ({
                                        ...item,
                                        dependsOn: item.dependsOn
                                          .filter(
                                            (dependency) =>
                                              dependency !== index,
                                          )
                                          .map((dependency) =>
                                            dependency > index
                                              ? dependency - 1
                                              : dependency,
                                          ),
                                      })),
                                  )
                                }
                                disabled={busy}
                              >
                                <Trash2 aria-hidden="true" />
                              </Button>
                            ) : null}
                          </div>
                          <FieldGroup spacing="comfortable">
                            <Field>
                              <FieldLabel
                                htmlFor={`workflow-step-${index}-name`}
                              >
                                Step name
                              </FieldLabel>
                              <Input
                                id={`workflow-step-${index}-name`}
                                value={step.name}
                                onChange={(event) =>
                                  updateStep(index, {
                                    name: event.target.value,
                                  })
                                }
                                disabled={busy}
                              />
                            </Field>
                            <Field>
                              <FieldLabel
                                htmlFor={`workflow-step-${index}-instructions`}
                              >
                                Instructions
                              </FieldLabel>
                              <Textarea
                                id={`workflow-step-${index}-instructions`}
                                rows={3}
                                value={step.instructions}
                                onChange={(event) =>
                                  updateStep(index, {
                                    instructions: event.target.value,
                                  })
                                }
                                disabled={busy}
                              />
                            </Field>
                            <FieldSet>
                              <FieldLegend variant="label">
                                Depends on
                              </FieldLegend>
                              {index === 0 ? (
                                <p className="text-xs text-muted-foreground">
                                  This step starts the Workflow and reads Task
                                  context from{" "}
                                  <code>rd.context.workflow.task</code>.
                                </p>
                              ) : (
                                <FieldGroup spacing="compact">
                                  {visibleSteps
                                    .slice(0, index)
                                    .map((candidate, dependency) => {
                                      const dependencyId = `workflow-step-${index}-dependency-${dependency}`;
                                      return (
                                        <Field
                                          orientation="horizontal"
                                          key={dependency}
                                        >
                                          <Checkbox
                                            id={dependencyId}
                                            checked={step.dependsOn.includes(
                                              dependency,
                                            )}
                                            onCheckedChange={(checked) =>
                                              updateStep(index, {
                                                dependsOn: checked
                                                  ? [
                                                      ...step.dependsOn,
                                                      dependency,
                                                    ]
                                                  : step.dependsOn.filter(
                                                      (item) =>
                                                        item !== dependency,
                                                    ),
                                              })
                                            }
                                            disabled={busy}
                                          />
                                          <FieldLabel htmlFor={dependencyId}>
                                            {candidate.name ||
                                              `Step ${dependency + 1}`}
                                          </FieldLabel>
                                        </Field>
                                      );
                                    })}
                                </FieldGroup>
                              )}
                            </FieldSet>
                            <div className="grid gap-3 sm:grid-cols-2">
                              <Field>
                                <FieldLabel
                                  htmlFor={`workflow-step-${index}-inputs`}
                                >
                                  Input fields{" "}
                                  <span className="font-normal text-muted-foreground">
                                    (one key:type per line)
                                  </span>
                                </FieldLabel>
                                <Textarea
                                  id={`workflow-step-${index}-inputs`}
                                  rows={3}
                                  placeholder="summary:string"
                                  value={step.inputs}
                                  onChange={(event) =>
                                    updateStep(index, {
                                      inputs: event.target.value,
                                    })
                                  }
                                  disabled={busy}
                                />
                              </Field>
                              <Field>
                                <FieldLabel
                                  htmlFor={`workflow-step-${index}-outputs`}
                                >
                                  Output fields{" "}
                                  <span className="font-normal text-muted-foreground">
                                    (one key:type per line)
                                  </span>
                                </FieldLabel>
                                <Textarea
                                  id={`workflow-step-${index}-outputs`}
                                  rows={3}
                                  placeholder="result:string"
                                  value={step.outputs}
                                  onChange={(event) =>
                                    updateStep(index, {
                                      outputs: event.target.value,
                                    })
                                  }
                                  disabled={busy}
                                />
                              </Field>
                            </div>
                            <Field>
                              <FieldLabel
                                htmlFor={`workflow-step-${index}-source`}
                              >
                                Script source
                              </FieldLabel>
                              <Textarea
                                id={`workflow-step-${index}-source`}
                                rows={8}
                                variant="code"
                                aria-describedby={`workflow-step-${index}-source-help`}
                                placeholder={
                                  "const request = rd.context.workflow.task.request;\nreturn { result: request };"
                                }
                                value={step.source}
                                onChange={(event) =>
                                  updateStep(index, {
                                    source: event.target.value,
                                  })
                                }
                                disabled={busy}
                              />
                              <FieldDescription
                                size="sm"
                                id={`workflow-step-${index}-source-help`}
                              >
                                Scripts receive mapped fields as{" "}
                                <code>input</code>. Task request and criteria
                                are available at{" "}
                                <code>rd.context.workflow.task</code>; return a
                                JSON object matching the output fields.
                              </FieldDescription>
                            </Field>
                            <div className="grid gap-3 sm:grid-cols-2">
                              <Field>
                                <FieldLabel
                                  htmlFor={`workflow-step-${index}-validator-criteria`}
                                >
                                  Step validation criteria{" "}
                                  <span className="font-normal text-muted-foreground">
                                    (one per line)
                                  </span>
                                </FieldLabel>
                                <Textarea
                                  id={`workflow-step-${index}-validator-criteria`}
                                  rows={3}
                                  value={step.validatorCriteria}
                                  onChange={(event) =>
                                    updateStep(index, {
                                      validatorCriteria: event.target.value,
                                    })
                                  }
                                  disabled={busy}
                                />
                              </Field>
                              <Field>
                                <FieldLabel
                                  htmlFor={`workflow-step-${index}-validator-source`}
                                >
                                  Step validator script
                                </FieldLabel>
                                <Textarea
                                  id={`workflow-step-${index}-validator-source`}
                                  rows={8}
                                  variant="code"
                                  value={step.validatorSource}
                                  onChange={(event) =>
                                    updateStep(index, {
                                      validatorSource: event.target.value,
                                    })
                                  }
                                  disabled={busy}
                                />
                              </Field>
                            </div>
                          </FieldGroup>
                          {!parseTypedFields(step.inputs).valid ||
                          !parseTypedFields(step.outputs).valid ? (
                            <p className="text-xs text-destructive">
                              Use unique field names with string, number,
                              integer, boolean, object or array&lt;type&gt;
                              types.
                            </p>
                          ) : null}
                        </article>
                      ))}
                    </section>
                  ) : null}
                  {!scriptValid ? (
                    <p role="status" className="text-xs text-muted-foreground">
                      Complete each script, typed output, node validator and
                      dependency mapping before saving.
                    </p>
                  ) : null}
                </div>
              ) : null}
              <div className="rounded-lg border p-3">
                <Field
                  orientation="horizontal"
                  data-disabled={busy || undefined}
                >
                  <Checkbox
                    id="workflow-enabled"
                    className="mt-0.5"
                    checked={enabled}
                    onCheckedChange={setEnabled}
                    disabled={busy}
                  />
                  <FieldContent>
                    <FieldLabel htmlFor="workflow-enabled">
                      Enabled for new tasks
                    </FieldLabel>
                    <FieldDescription size="sm">
                      Disabled Workflows remain available in saved Task history.
                    </FieldDescription>
                  </FieldContent>
                </Field>
              </div>
              {error ? (
                <p role="alert" className="text-sm text-destructive">
                  {error}
                </p>
              ) : null}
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
            <Button type="submit" disabled={busy || !formValid}>
              {busy ? "Saving…" : "Save Workflow"}
            </Button>
          </footer>
        </form>
      </DialogContent>
    </Dialog>
  );
}
