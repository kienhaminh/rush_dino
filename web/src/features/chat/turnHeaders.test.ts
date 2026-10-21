import { expect, test } from "bun:test";
import { turnHeaders } from "./turnHeaders";

test("a turn's steps head its first reply even when that reply has no trace link", () => {
  const headers = turnHeaders([
    { role: "user", traceId: "t1" },
    { role: "assistant", traceId: null },
    { role: "assistant", traceId: "t1" },
    { role: "assistant", traceId: "t1" },
  ]);
  expect([...headers]).toEqual([[1, "t1"]]);
});

test("each turn gets its own header and the run in flight gets none", () => {
  const headers = turnHeaders(
    [
      { role: "user", traceId: "t1" },
      { role: "assistant", traceId: "t1" },
      { role: "user", traceId: "t2" },
      { role: "assistant", traceId: "t2" },
    ],
    "t2",
  );
  expect([...headers]).toEqual([[1, "t1"]]);
});
