/** `waiting` is amber, so only states that wait on the operator use it;
 * queued work reads as working (blue). */
export type DinoTone = "idle" | "working" | "waiting";
export type DinoStatus = { label: string; tone: DinoTone };

type RunLike = {
  state: string;
  activeTool?: string | null;
  abortRequested?: boolean;
};

const toolLabels: Record<string, string> = {
  web_search: "Searching the web",
  web_fetch: "Reading a web page",
  grep: "Searching files",
  glob: "Searching files",
  memory_search: "Searching memory",
  conversation_history: "Looking back at the chat",
  skill_search: "Looking for a skill",
  skill_load: "Loading a skill",
  tool_search: "Looking for a tool",
  read: "Reading a file",
  write: "Writing a file",
  edit: "Editing a file",
  bash: "Running a command",
  command: "Running a command",
  message_agent: "Messaging a bot",
  spawn_agents: "Starting bots",
  agent_team: "Coordinating bots",
  session_send: "Messaging a bot",
  message: "Messaging a bot",
  session_manage: "Managing sessions",
  agent_inbox: "Checking the inbox",
  agent_delete: "Removing an agent",
  memory_write: "Saving to memory",
  image: "Working on an image",
  request_user_input: "Waiting for you",
};

function toolLabel(tool: string): string {
  const known = toolLabels[tool];
  if (known) return known;
  // Connector tools are named `<server>__<tool>`.
  const [server, name] = tool.split("__");
  if (server && name) return `Calling ${server}`;
  return `Using ${tool.replaceAll("_", " ")}`;
}

export function liveTeammateCount(
  trace: { spans: { kind: string; status: string }[] } | undefined,
): number {
  if (!trace) return 0;
  return trace.spans.filter(
    (span) => span.kind === "delegation" && span.status === "running",
  ).length;
}

/** What Dino is doing now, from the conversation's active run. */
export function dinoStatus(
  run: RunLike | null | undefined,
  liveTeammates = 0,
): DinoStatus {
  if (!run) return { label: "Active", tone: "idle" };
  if (run.abortRequested) return { label: "Stopping", tone: "working" };
  switch (run.state) {
    case "queued":
      return { label: "Queued", tone: "working" };
    case "awaiting_approval":
      return { label: "Waiting for your approval", tone: "waiting" };
    case "awaiting_input":
      return { label: "Waiting for you", tone: "waiting" };
    case "blocked":
      return { label: "Blocked", tone: "waiting" };
  }
  if (liveTeammates > 1) {
    return {
      label: `Working with ${liveTeammates} bots`,
      tone: "working",
    };
  }
  const tool = run.activeTool;
  if (!tool) return { label: "Thinking", tone: "working" };
  const label = toolLabel(tool);
  return { label, tone: tool === "request_user_input" ? "waiting" : "working" };
}
