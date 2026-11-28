import type { AgentLoop } from "./api";

export type SchedulePreset =
  | "hourly"
  | "daily_morning"
  | "weekdays_9am"
  | "weekly_friday"
  | "interval"
  | "cron";

export const PRESET_CRON: Partial<Record<SchedulePreset, string>> = {
  hourly: "0 * * * *",
  daily_morning: "0 7 * * *",
  weekdays_9am: "0 9 * * 1-5",
  weekly_friday: "0 9 * * 5",
};

export function detectPreset(loop?: AgentLoop): SchedulePreset {
  if (!loop) return "daily_morning";
  if (loop.cronExpr === "0 * * * *") return "hourly";
  if (loop.cronExpr === "0 7 * * *") return "daily_morning";
  if (loop.cronExpr === "0 9 * * 1-5") return "weekdays_9am";
  if (loop.cronExpr === "0 9 * * 5") return "weekly_friday";
  return loop.cronExpr ? "cron" : "interval";
}

export function formatSchedule(loop: AgentLoop): string {
  const tz = loop.timezone ? ` (${loop.timezone})` : "";
  if (loop.cronExpr) {
    if (loop.cronExpr === "0 * * * *") return `Hourly${tz}`;
    if (loop.cronExpr === "0 7 * * *") return `Daily 07:00${tz}`;
    if (loop.cronExpr === "0 9 * * 1-5") return `Weekdays 09:00${tz}`;
    if (loop.cronExpr === "0 9 * * 5") return `Fridays 09:00${tz}`;
    return `Cron: ${loop.cronExpr}${tz}`;
  }
  const secs = loop.intervalSecs ?? 0;
  if (secs >= 3600 && secs % 3600 === 0) return `Every ${secs / 3600}h`;
  if (secs >= 60 && secs % 60 === 0) return `Every ${secs / 60}m`;
  return `Every ${secs}s`;
}

export function formatStamp(iso: string | null | undefined): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString([], {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}
