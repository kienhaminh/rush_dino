export const panelTemplateRegistry = {
  TaskOverview: {
    name: "TaskOverview",
    signature: "TaskOverview(dataRef)",
    description:
      "Task counts, a status chart, and the task table from one tasks binding.",
  },
  ProjectOverview: {
    name: "ProjectOverview",
    signature: "ProjectOverview(dataRef)",
    description:
      "Project counts and the project table from one projects binding.",
  },
  WorkflowStatus: {
    name: "WorkflowStatus",
    signature: "WorkflowStatus(dataRef)",
    description:
      "Workflow counts, a status chart, and the workflow table from one workflows binding.",
  },
  ReviewList: {
    name: "ReviewList",
    signature: "ReviewList(dataRef)",
    description:
      "The table from any binding followed by the local review checkbox.",
  },
} as const;

export const panelRegistry = {
  Panel: {
    name: "Panel",
    signature: "Panel(children)",
    description: "The single root that contains the panel components.",
  },
  Text: {
    name: "Text",
    signature: "Text(text)",
    description: "A short heading or explanatory sentence.",
  },
  Metrics: {
    name: "Metrics",
    signature: "Metrics(dataRef)",
    description: "Snapshot counts from a named server data binding.",
  },
  DataTable: {
    name: "DataTable",
    signature: "DataTable(dataRef)",
    description:
      "Rows from a named binding with local filter and sort controls.",
  },
  BarChart: {
    name: "BarChart",
    signature: "BarChart(dataRef)",
    description: "A compact visualization of snapshot counts from a binding.",
  },
  Checklist: {
    name: "Checklist",
    signature: "Checklist()",
    description: "A durable local review checkbox that does not complete work.",
  },
  ...panelTemplateRegistry,
} as const;

export const panelActionRegistry = {
  OpenEntity: {
    name: "OpenEntity",
    signature: "OpenEntity(actionId)",
    description:
      "The host opens a server-admitted entity from an automatic row button.",
  },
} as const;

function promptList(
  entries: ReadonlyArray<{ signature: string; description: string }>,
): string {
  return entries
    .map(({ signature, description }) => `- \`${signature}\`: ${description}`)
    .join("\n");
}

export function createPanelPrompt(): string {
  const templateNames = new Set<string>(Object.keys(panelTemplateRegistry));
  const templates = promptList(Object.values(panelTemplateRegistry));
  const components = promptList(
    Object.values(panelRegistry).filter(
      (component) =>
        component.name !== panelRegistry.Panel.name &&
        !templateNames.has(component.name),
    ),
  );
  const internalAction = Object.values(panelActionRegistry)
    .map(({ description }) => description)
    .join(" ");
  return `Propose a compact RushDino interactive panel. The server resolves its read-only snapshot from the bindings in your message tool call.\n\nSet the openui block source to exactly one assignment (without Markdown fences). Prefer one template with a short title:\n\`\`\`openui\nroot = Panel([Text("..."), TaskOverview("binding")])\n\`\`\`\n\nTemplates:\n${templates}\n\nTaskOverview, ProjectOverview, and WorkflowStatus need a tasks, projects, or workflows binding respectively. Use one template per binding.\n\nOnly when no template fits, compose components directly:\n\`\`\`openui\nroot = Panel([Text("..."), Metrics("binding"), DataTable("binding"), BarChart("binding"), Checklist()])\n\`\`\`\n\nComponents:\n${components}\n\nUse only the templates and components listed above. Use only names declared in the openui block bindings array. Choose projects, tasks, or workflows as each binding kind. Only use projectId when it is a known existing project; omit it to use the current scope. The server supplies all rows, counts and row actions. Keep text concise. Do not invent values, identifiers, actions, URLs, CSS, HTML, or additional statements. Do not use expressions, references, objects, state declarations, queries, mutations, or action steps. The host owns navigation and persistence.\n\n${internalAction} The renderer creates these row buttons from server-provided action IDs. Never emit an action call; panel source cannot choose action IDs.\n`;
}
