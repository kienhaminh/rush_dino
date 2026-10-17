export type DinoTone = "idle" | "working" | "waiting";
export type DinoStatus = { label: string; tone: DinoTone };

type RunLike = {
  state: string;
  activeTool?: string | null;
  abortRequested?: boolean;
};

const toolLabels: [string[], string][] = [
  [
    [
      "web_search",
      "web_fetch",
      "grep",
      "glob",
      "library_search",
      "memory_search",
      "knowledge_graph",
      "conversation_history",
      "skill_search",
      "tool_search",
    ],
    "Searching",
  ],
  [["read", "skill_load"], "Reading"],
  [["write", "edit"], "Writing files"],
  [["bash", "command", "coding_agent"], "Running a command"],
  [
    [
      "delegate",
      "agent_team",
      "spawn_agents",
      "session_send",
      "session_manage",
      "agent_inbox",
      "message",
    ],
    "Working with teammates",
  ],
  [["memory_write"], "Remembering"],
  [["request_user_input"], "Waiting for you"],
];

/** What Dino is doing now, from the conversation's active run. */
export function dinoStatus(run: RunLike | null | undefined): DinoStatus {
  if (!run) return { label: "Active", tone: "idle" };
  if (run.abortRequested) return { label: "Stopping", tone: "working" };
  switch (run.state) {
    case "queued":
      return { label: "Queued", tone: "waiting" };
    case "awaiting_approval":
      return { label: "Waiting for your approval", tone: "waiting" };
    case "awaiting_input":
      return { label: "Waiting for you", tone: "waiting" };
    case "blocked":
      return { label: "Blocked", tone: "waiting" };
  }
  const tool = run.activeTool;
  if (!tool) return { label: "Thinking", tone: "working" };
  const label = toolLabels.find(([names]) => names.includes(tool))?.[1];
  if (label === "Waiting for you") return { label, tone: "waiting" };
  return { label: label ?? `Using ${tool}`, tone: "working" };
}
