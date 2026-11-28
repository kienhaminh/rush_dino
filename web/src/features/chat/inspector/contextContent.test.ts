import { expect, test } from "bun:test";
import { contextBlocks } from "./context-content-blocks";

test("separates tool definitions without dropping multiline descriptions", () => {
  const blocks = contextBlocks(
    "Tool definitions",
    'read\nRead a file.\n\nKeep line numbers.\n{"type":"object","properties":{"path":{"type":"string"}}}\n\nwrite\nWrite a file.\n{"type":"object"}',
  );
  expect(blocks).toHaveLength(2);
  expect(blocks[0]?.title).toBe("read");
  expect(blocks[0]?.body).toBe("Read a file.\n\nKeep line numbers.");
  expect(blocks[0]?.schema).toContain('  "type": "object"');
});
test("keeps truncated or unrecognized tool text visible", () => {
  const input = 'read\nRead a file.\n{"type":"obj';
  expect(contextBlocks("Tool definitions", input)).toEqual([{ body: input }]);
});
test("separates roles while retaining tool calls", () => {
  const blocks = contextBlocks(
    "Messages",
    'User\n\nHello\n\nAssistant\n\nChecking.\n\nTool call: read\n\n{"path":"a.txt"}',
  );
  expect(blocks.map((b) => b.title)).toEqual(["User", "Assistant"]);
  expect(blocks[1]?.body).toContain('Tool call: read\n\n{"path":"a.txt"}');
});
test("preserves role names inside fenced examples", () => {
  const input = "User\n\nExample:\n```text\n\nAssistant\n\nexample\n```";
  expect(contextBlocks("Messages", input)).toEqual([
    { title: "User", body: "Example:\n```text\n\nAssistant\n\nexample\n```" },
  ]);
});

test("formats embedded JSON without changing fenced code", async () => {
  const { formatContextText } = await import("./context-content-blocks");
  const value =
    'Tool call: read\n\n{"path":"a.txt"}\n\n```text\n{"keep":"compact"}\n```';
  const formatted = formatContextText(value);
  expect(formatted).toContain('```json\n{\n  "path": "a.txt"\n}\n```');
  expect(formatted).toContain('```text\n{"keep":"compact"}\n```');
});
