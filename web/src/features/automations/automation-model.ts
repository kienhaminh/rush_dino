import type { CronJob, CronRun, CronSchedule } from "./api";

export const WEEKDAYS = [
  "Sunday",
  "Monday",
  "Tuesday",
  "Wednesday",
  "Thursday",
  "Friday",
  "Saturday",
];

const UNITS = [
  { seconds: 86_400, one: "day", many: "days" },
  { seconds: 3_600, one: "hour", many: "hours" },
  { seconds: 60, one: "minute", many: "minutes" },
  { seconds: 1, one: "second", many: "seconds" },
];

function every(count: number, one: string, many: string) {
  return count === 1 ? `Every ${one}` : `Every ${count} ${many}`;
}

function exact(field: string, max: number): number | null {
  if (!/^\d+$/.test(field)) return null;
  const value = Number(field);
  return value <= max ? value : null;
}

function step(field: string): number | null {
  const match = /^\*\/(\d+)$/.exec(field);
  return match ? Number(match[1]) : null;
}

const pad = (value: number) => String(value).padStart(2, "0");

/** The server's cron grammar: five fields, each `*`, `*\/n` or one value. */
function describeCron(expr: string): string {
  const fields = expr.trim().split(/\s+/);
  if (fields.length !== 5) return `Cron ${expr}`;
  const [minute = "", hour = "", dayOfMonth = "", month = "", dayOfWeek = ""] =
    fields;
  const m = exact(minute, 59);
  const h = exact(hour, 23);
  const dom = exact(dayOfMonth, 31);
  const dow = exact(dayOfWeek, 6);
  const anyDate = dayOfMonth === "*" && month === "*" && dayOfWeek === "*";
  if (m !== null && h !== null && month === "*") {
    const at = `at ${pad(h)}:${pad(m)}`;
    if (anyDate) return `Every day ${at}`;
    if (dayOfMonth === "*" && dow !== null)
      return `Every ${WEEKDAYS[dow]} ${at}`;
    if (dayOfWeek === "*" && dom !== null) return `Monthly on day ${dom} ${at}`;
  }
  if (anyDate && m !== null && hour === "*") return `Every hour at :${pad(m)}`;
  const minuteStep = step(minute);
  if (anyDate && minuteStep !== null && hour === "*")
    return every(minuteStep, "minute", "minutes");
  const hourStep = step(hour);
  if (anyDate && hourStep !== null && m === 0)
    return every(hourStep, "hour", "hours");
  return `Cron ${expr}`;
}

export function describeSchedule(schedule: CronSchedule): string {
  switch (schedule.kind) {
    case "every": {
      const seconds = schedule.interval_seconds;
      const unit =
        UNITS.find((u) => seconds >= u.seconds && seconds % u.seconds === 0) ??
        UNITS[UNITS.length - 1]!;
      return every(seconds / unit.seconds, unit.one, unit.many);
    }
    case "at": {
      const date = new Date(schedule.run_at);
      return Number.isNaN(date.getTime())
        ? `Once at ${schedule.run_at}`
        : `Once on ${date.toLocaleString(undefined, {
            dateStyle: "medium",
            timeStyle: "short",
          })}`;
    }
    case "cron":
      return describeCron(schedule.expr);
  }
}

export type StatusTone = "destructive" | "default" | "outline" | "attention";
export type AutomationStatus = { label: string; tone: StatusTone };

/**
 * What stops or holds a job, in the order a reader needs it; null when the
 * job is simply waiting for its next run.
 */
export function automationStatus(
  job: CronJob,
  masterSwitchOff: boolean,
): AutomationStatus | null {
  if (job.pausedReason) return { label: "Auto-paused", tone: "destructive" };
  if (job.state === "running") return { label: "Running", tone: "default" };
  if (!job.enabled) return { label: "Paused", tone: "outline" };
  if (job.state === "error") return { label: "Error", tone: "destructive" };
  if (masterSwitchOff) return { label: "Master switch off", tone: "attention" };
  return null;
}

export type AutomationFilter = "all" | "active" | "paused";

export function automationFilter(job: CronJob): "active" | "paused" {
  return job.enabled && !job.pausedReason ? "active" : "paused";
}

export function filterCounts(jobs: CronJob[]) {
  const active = jobs.filter((job) => automationFilter(job) === "active");
  return {
    all: jobs.length,
    active: active.length,
    paused: jobs.length - active.length,
  };
}

export function nextRunText(value: string | null, now = Date.now()): string {
  if (!value) return "Not scheduled";
  const time = Date.parse(value);
  if (Number.isNaN(time)) return value;
  const seconds = (time - now) / 1000;
  if (seconds <= 0) return "Due now";
  if (seconds < 60) return "in under a minute";
  const unit = UNITS.slice(0, 3).find((u) => seconds >= u.seconds)!;
  const count = Math.round(seconds / unit.seconds);
  return `in ${count} ${count === 1 ? unit.one : unit.many}`;
}

export type RunDot = CronRun["status"] | "none";

/** The newest seven runs, newest first, padded with empty slots. */
export function runDots(runs: CronRun[], size = 7): RunDot[] {
  const dots: RunDot[] = runs.slice(0, size).map((run) => run.status);
  while (dots.length < size) dots.push("none");
  return dots;
}

export function autoPausedNotice(job: CronJob): string {
  const count = job.consecutiveFailures;
  return `${job.name} was auto-paused after ${count} ${count === 1 ? "failure" : "failures"}.`;
}

export type ScheduleForm =
  | { repeat: "every"; every: string; unit: "minutes" | "hours" | "days" }
  | { repeat: "daily"; time: string }
  | { repeat: "weekly"; time: string; weekday: string };

const UNIT_SECONDS = { minutes: 60, hours: 3_600, days: 86_400 };

/** The schedule the create form describes, or null while it is incomplete. */
export function scheduleFromForm(form: ScheduleForm): CronSchedule | null {
  if (form.repeat === "every") {
    if (!/^\d+$/.test(form.every.trim())) return null;
    const count = Number(form.every);
    if (count < 1) return null;
    return { kind: "every", interval_seconds: count * UNIT_SECONDS[form.unit] };
  }
  const match = /^(\d{1,2}):(\d{2})$/.exec(form.time);
  if (!match) return null;
  const [hour, minute] = [Number(match[1]), Number(match[2])];
  if (hour > 23 || minute > 59) return null;
  const day = form.repeat === "weekly" ? form.weekday : "*";
  return { kind: "cron", expr: `${minute} ${hour} * * ${day}` };
}
