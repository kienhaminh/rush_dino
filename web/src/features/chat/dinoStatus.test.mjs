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
  test("says what the tool is doing", () => {
    const label = (activeTool) =>
      dinoStatus({ state: "running", activeTool }).label;
    expect(label("web_search")).toBe("Searching the web");
    expect(label("web_fetch")).toBe("Reading a web page");
    expect(label("bash")).toBe("Running a command");
    expect(label("delegate")).toBe("Handing off to a teammate");
    expect(label("workflow")).toBe("Setting up a workflow");
    expect(label("memory_write")).toBe("Saving to memory");
    expect(label("write")).toBe("Writing a file");
  });
  test("names the server of a connector tool", () => {
    expect(
      dinoStatus({ state: "running", activeTool: "notion__search" }).label,
    ).toBe("Calling notion");
  });
  test("falls back to the tool name in words", () => {
    expect(dinoStatus({ state: "running", activeTool: "new_tool" }).label).toBe(
      "Using new tool",
    );
  });
  test("waits on the user", () => {
    expect(dinoStatus({ state: "awaiting_approval" })).toEqual({
      label: "Waiting for your approval",
      tone: "waiting",
    });
    expect(
      dinoStatus({ state: "running", activeTool: "request_user_input" }).tone,
    ).toBe("waiting");
  });
  test("stopping wins over the run state", () => {
    expect(
      dinoStatus({ state: "running", activeTool: "bash", abortRequested: true })
        .label,
    ).toBe("Stopping");
  });
});
