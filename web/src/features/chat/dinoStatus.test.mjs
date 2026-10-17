import { describe, expect, test } from "bun:test";
import { dinoStatus } from "./dinoStatus.ts";

describe("dinoStatus", () => {
  test("idle without an active run", () => {
    expect(dinoStatus(null)).toEqual({ label: "Active", tone: "idle" });
  });
  test("thinking while running without a tool", () => {
    expect(dinoStatus({ state: "running", activeTool: null })).toEqual({
      label: "Thinking",
      tone: "working",
    });
  });
  test("names the kind of tool work", () => {
    expect(dinoStatus({ state: "running", activeTool: "web_search" }).label).toBe("Searching");
    expect(dinoStatus({ state: "running", activeTool: "bash" }).label).toBe("Running a command");
    expect(dinoStatus({ state: "running", activeTool: "delegate" }).label).toBe("Working with teammates");
    expect(dinoStatus({ state: "running", activeTool: "project" }).label).toBe("Using project");
  });
  test("waits on the user", () => {
    expect(dinoStatus({ state: "awaiting_approval" })).toEqual({
      label: "Waiting for your approval",
      tone: "waiting",
    });
    expect(dinoStatus({ state: "running", activeTool: "request_user_input" }).tone).toBe("waiting");
  });
  test("stopping wins over the run state", () => {
    expect(dinoStatus({ state: "running", activeTool: "bash", abortRequested: true }).label).toBe("Stopping");
  });
});
