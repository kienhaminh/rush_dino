import type { QuietIconName } from "@/components/QuietIcon";

// Historical traces retain tool names that are no longer advertised to models.
const subjects: Record<string, [string, string, QuietIconName]> = {
  cron_manage: ["a schedule", "schedules", "schedule"],
  workflow: ["a workflow", "workflows", "workflows"],
  project: ["a project", "projects", "folder"],
  task: ["a task", "tasks", "task"],
  spec: ["a spec", "specs", "file"],
  agent_team: ["a team", "teams", "agents"],
  conversation_history: ["a conversation", "conversations", "history"],
  session_manage: ["a session", "sessions", "chat"],
};

type Action = [
  live: string,
  done: string,
  icon?: QuietIconName,
  plural?: boolean,
];
const actions: Record<string, Action> = {
  create: ["Creating", "Created", "plus"],
  update: ["Updating", "Updated", "pen"],
  delete: ["Deleting", "Deleted", "trash"],
  remove: ["Deleting", "Deleted", "trash"],
  get: ["Checking", "Checked"],
  read: ["Reading", "Read"],
  list: ["Listing", "Listed", undefined, true],
  search: ["Searching", "Searched", "search", true],
  pause: ["Pausing", "Paused", "pause"],
  resume: ["Resuming", "Resumed", "play"],
  start: ["Starting", "Started", "play"],
  run_now: ["Triggering", "Triggered", "play"],
  trigger: ["Triggering", "Triggered", "play"],
  cancel: ["Cancelling", "Cancelled", "stop"],
  retry: ["Retrying", "Retried", "refresh"],
  dispatch: ["Dispatching work to", "Dispatched work to", "send"],
};

export function traceAction(tool: string, action: string | null) {
  const subject = Object.hasOwn(subjects, tool) ? subjects[tool] : undefined;
  if (!subject) return null;
  const [one, many, baseIcon] = subject;
  if (tool === "cron_manage" && (action === "list_runs" || action === "runs")) {
    return {
      icon: "history" as const,
      live: () => "Checking schedule runs",
      done: () => "Checked schedule runs",
    };
  }
  const operation = action && Object.hasOwn(actions, action) ? actions[action] : undefined;
  if (!operation) {
    const name = `${one.slice(2)} tool`;
    return {
      icon: baseIcon,
      live: () => `Using ${name}`,
      done: () => `Used ${name}`,
    };
  }
  const [live, done, icon, plural] = operation;
  const scheduleIcons: Record<string, QuietIconName> = {
    create: "scheduleAdd",
    update: "scheduleEdit",
    delete: "scheduleDelete",
    remove: "scheduleDelete",
  };
  return {
    icon:
      (tool === "cron_manage" && action && scheduleIcons[action]) ||
      icon ||
      baseIcon,
    live: () => `${live} ${plural ? many : one}`,
    done: () => `${done} ${plural ? many : one}`,
  };
}
