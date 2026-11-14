import { expect, test } from "bun:test";
import { workspaceUrl } from "./workspaceUrl";

test.each([
  ["/chat#/chat", "/chat"],
  ["/agents/abc", "/agents/abc"],
  ["/settings?section=providers", "/settings?section=providers"],
  ["/chat#/settings?section=providers", "/settings?section=providers"],
  ["/#/chat", "/chat"],
  ["/#/agents/abc?tab=activity#file", "/agents/abc?tab=activity#file"],
  ["/chat#workspace-content", "/chat#workspace-content"],
  ["/#//other.example/path", "/#//other.example/path"],
  ["/", "/"],
])("normalizes workspace entry %s to %s", (input, expected) => {
  expect(workspaceUrl(new URL(input, "http://localhost:5173"))).toBe(expected);
});
