import { expect, test } from "bun:test";
import install from "./pi_observer";

// Exercises the shipped extension callback, independently of the Rust fake RPC CLI.
test("the Pi extension blocks tools unless the host explicitly approves", async () => {
  let toolCall: (event: unknown, context: unknown) => Promise<unknown>;
  let registered = false;
  install({
    on(event: string, handler: typeof toolCall) {
      expect(event).toBe("tool_call");
      toolCall = handler;
    },
    registerCommand() {
      expect(typeof toolCall).toBe("function");
      registered = true;
    },
  });
  expect(registered).toBe(true);
  const event = { toolName: "bash", input: { command: "git status" } };
  let request: string | undefined;
  const allowed = await toolCall!(event, { ui: { confirm: async (_title: string, message: string) => {
    request = message;
    return true;
  } } });
  expect(allowed).toBeUndefined();
  expect(JSON.parse(request!.slice("RUSHDINO_TOOL_PERMISSION:".length))).toEqual(event);
  for (const confirm of [async () => false, async () => { throw new Error("disconnected"); }]) {
    expect(await toolCall!(event, { ui: { confirm } })).toMatchObject({ block: true });
  }
  expect(await toolCall!({ toolName: "unapproved_extension" }, {})).toMatchObject({ block: true });
  expect(await toolCall!({ toolName: "write", input: { content: "x".repeat(256_001) } }, {})).toMatchObject({ block: true });
});
