import { expect, test } from "bun:test";
import { isOutgoingRecorded, type OutgoingMessage } from "./outgoingMessage";
import type { Message } from "../api";

const message = (
  id: string,
  role = "user",
  content = "hello",
  traceId?: string,
): Message => ({
  id,
  role,
  content,
  traceId,
  created_at: "2026-11-01T00:00:00Z",
});
const outgoing: OutgoingMessage = {
  body: { message: "hello", skillNames: [] },
  createdAt: "2026-11-01T00:00:01Z",
  previousIds: new Set(["old"]),
};

test("keeps the outgoing message through admission and stale conversation refreshes", () => {
  expect(isOutgoingRecorded(outgoing, [message("old")], "new-trace")).toBe(
    false,
  );
  expect(
    isOutgoingRecorded(
      outgoing,
      [message("old"), message("reply", "assistant")],
      "new-trace",
    ),
  ).toBe(false);
  expect(
    isOutgoingRecorded(
      outgoing,
      [message("old"), message("new", "user", "hello", "new-trace")],
      "new-trace",
    ),
  ).toBe(true);
});

test("reconciles before the submit response and handles messages without trace metadata", () => {
  expect(isOutgoingRecorded(outgoing, [message("new")])).toBe(true);
  expect(isOutgoingRecorded(outgoing, [message("new")], "new-trace")).toBe(
    true,
  );
  expect(
    isOutgoingRecorded(outgoing, [message("new", "user", "different")]),
  ).toBe(false);
  expect(
    isOutgoingRecorded(
      outgoing,
      [message("new", "user", "hello", "other-trace")],
      "new-trace",
    ),
  ).toBe(false);
});
