import { describe, expect, test } from "bun:test";
import type { CronJob, CronRun } from "./api";
import {
  automationFilter,
  automationStatus,
  autoPausedNotice,
  describeSchedule,
  filterCounts,
  nextRunText,
  runDots,
  scheduleFromForm,
} from "./automation-model";

function job(overrides: Partial<CronJob> = {}): CronJob {
  return {
    id: "cron_1",
    name: "Morning digest",
    description: "",
    schedule: { kind: "cron", expr: "0 9 * * *" },
    timezone: "UTC",
    target: { kind: "agent_turn", message: "Summarise" },
    enabled: true,
    reentrant: false,
    state: "active",
    lastRunAt: null,
    nextRunAt: "2026-11-02T09:00:00Z",
    lastError: null,
    createdAt: "2026-11-01T00:00:00Z",
    updatedAt: "2026-11-01T00:00:00Z",
    consecutiveFailures: 0,
    failingRunIds: [],
    pausedReason: null,
    pausedAt: null,
    ...overrides,
  };
}

function run(status: CronRun["status"]): CronRun {
  return {
    id: `run_${status}`,
    jobId: "cron_1",
    status,
    triggerKind: "schedule",
    summary: null,
    error: null,
    sessionId: null,
    workflowId: null,
    startedAt: "2026-11-01T00:00:00Z",
    completedAt: null,
    createdAt: "2026-11-01T00:00:00Z",
  };
}

describe("describeSchedule", () => {
  test("names intervals in the largest whole unit", () => {
    expect(describeSchedule({ kind: "every", interval_seconds: 14_400 })).toBe(
      "Every 4 hours",
    );
    expect(describeSchedule({ kind: "every", interval_seconds: 60 })).toBe(
      "Every minute",
    );
    expect(describeSchedule({ kind: "every", interval_seconds: 90 })).toBe(
      "Every 90 seconds",
    );
    expect(describeSchedule({ kind: "every", interval_seconds: 86_400 })).toBe(
      "Every day",
    );
  });

  test("reads daily, weekly, monthly and hourly cron expressions", () => {
    expect(describeSchedule({ kind: "cron", expr: "0 2 * * *" })).toBe(
      "Every day at 02:00",
    );
    expect(describeSchedule({ kind: "cron", expr: "0 10 * * 1" })).toBe(
      "Every Monday at 10:00",
    );
    expect(describeSchedule({ kind: "cron", expr: "30 17 15 * *" })).toBe(
      "Monthly on day 15 at 17:30",
    );
    expect(describeSchedule({ kind: "cron", expr: "15 * * * *" })).toBe(
      "Every hour at :15",
    );
    expect(describeSchedule({ kind: "cron", expr: "*/5 * * * *" })).toBe(
      "Every 5 minutes",
    );
    expect(describeSchedule({ kind: "cron", expr: "0 */6 * * *" })).toBe(
      "Every 6 hours",
    );
  });

  test("falls back to the expression when it has no plain reading", () => {
    expect(describeSchedule({ kind: "cron", expr: "0 9 1 6 *" })).toBe(
      "Cron 0 9 1 6 *",
    );
  });

  test("names a one-off run with its date", () => {
    expect(
      describeSchedule({ kind: "at", run_at: "not a date" }).startsWith("Once"),
    ).toBe(true);
  });
});

describe("automationStatus", () => {
  test("an auto-pause outranks every other state", () => {
    expect(
      automationStatus(
        job({ pausedReason: "auto_paused_failures", enabled: false }),
        true,
      ),
    ).toEqual({ label: "Auto-paused", tone: "destructive" });
  });

  test("a running job says so before its pause", () => {
    expect(automationStatus(job({ state: "running" }), false)).toEqual({
      label: "Running",
      tone: "default",
    });
  });

  test("a paused job reads Paused", () => {
    expect(
      automationStatus(job({ enabled: false, state: "paused" }), false),
    ).toEqual({ label: "Paused", tone: "outline" });
  });

  test("an active job waits on the master switch when it is off", () => {
    expect(automationStatus(job(), true)).toEqual({
      label: "Master switch off",
      tone: "attention",
    });
  });

  test("an errored job reads Error", () => {
    expect(automationStatus(job({ state: "error" }), false)).toEqual({
      label: "Error",
      tone: "destructive",
    });
  });

  test("an active job with nothing to flag shows its next run instead", () => {
    expect(automationStatus(job(), false)).toBeNull();
  });
});

describe("filters", () => {
  test("auto-paused and paused jobs count as paused", () => {
    const jobs = [
      job({ id: "a" }),
      job({ id: "b", enabled: false, state: "paused" }),
      job({ id: "c", pausedReason: "auto_paused_failures" }),
      job({ id: "d", state: "running" }),
    ];
    expect(jobs.map(automationFilter)).toEqual([
      "active",
      "paused",
      "paused",
      "active",
    ]);
    expect(filterCounts(jobs)).toEqual({ all: 4, active: 2, paused: 2 });
  });
});

describe("nextRunText", () => {
  const now = Date.parse("2026-11-01T12:00:00Z");
  test("speaks in the nearest whole unit", () => {
    expect(nextRunText("2026-11-01T12:00:20Z", now)).toBe("in under a minute");
    expect(nextRunText("2026-11-01T12:05:00Z", now)).toBe("in 5 minutes");
    expect(nextRunText("2026-11-01T13:00:00Z", now)).toBe("in 1 hour");
    expect(nextRunText("2026-11-01T20:00:00Z", now)).toBe("in 8 hours");
    expect(nextRunText("2026-11-03T12:00:00Z", now)).toBe("in 2 days");
  });

  test("a time already passed is due", () => {
    expect(nextRunText("2026-11-01T11:00:00Z", now)).toBe("Due now");
  });

  test("no next run says so", () => {
    expect(nextRunText(null, now)).toBe("Not scheduled");
  });
});

describe("runDots", () => {
  test("keeps the newest seven and pads with empty slots", () => {
    expect(runDots([run("error"), run("ok"), run("blocked")])).toEqual([
      "error",
      "ok",
      "blocked",
      "none",
      "none",
      "none",
      "none",
    ]);
    expect(runDots(Array.from({ length: 9 }, () => run("ok")))).toHaveLength(7);
  });
});

describe("autoPausedNotice", () => {
  test("names the job and its failure count", () => {
    expect(
      autoPausedNotice(
        job({ name: "Dependency check", consecutiveFailures: 3 }),
      ),
    ).toBe("Dependency check was auto-paused after 3 failures.");
    expect(
      autoPausedNotice(job({ name: "Digest", consecutiveFailures: 1 })),
    ).toBe("Digest was auto-paused after 1 failure.");
  });
});

describe("scheduleFromForm", () => {
  test("builds an interval in seconds", () => {
    expect(
      scheduleFromForm({ repeat: "every", every: "4", unit: "hours" }),
    ).toEqual({ kind: "every", interval_seconds: 14_400 });
  });

  test("builds daily and weekly cron expressions from a time", () => {
    expect(scheduleFromForm({ repeat: "daily", time: "09:30" })).toEqual({
      kind: "cron",
      expr: "30 9 * * *",
    });
    expect(
      scheduleFromForm({ repeat: "weekly", time: "18:00", weekday: "5" }),
    ).toEqual({ kind: "cron", expr: "0 18 * * 5" });
  });

  test("refuses an interval that is not a positive whole number", () => {
    expect(
      scheduleFromForm({ repeat: "every", every: "0", unit: "minutes" }),
    ).toBeNull();
    expect(
      scheduleFromForm({ repeat: "every", every: "1.5", unit: "minutes" }),
    ).toBeNull();
    expect(scheduleFromForm({ repeat: "daily", time: "" })).toBeNull();
  });
});
