import { expect, test } from "bun:test";
import { turnLayout } from "./turnLayout";

const at = (s: number) => `2026-10-21T02:10:${String(s).padStart(2, "0")}Z`;

for (const activeTraceId of [undefined, "t1"]) {
  test(`same-run messages keep their identities and trace access ${activeTraceId ? "while working" : "after completion"}`, () => {
    const layout = turnLayout(
      [
        { id: "u", role: "user", content: "go", created_at: at(0) },
        {
          id: "a",
          role: "assistant",
          content: "Checking.",
          created_at: at(1),
          tool_calls: [{ name: "bash" }],
        },
        {
          id: "b",
          role: "assistant",
          content: "Checking.",
          created_at: at(2),
          traceId: "t1",
        },
      ],
      activeTraceId,
    );
    expect([...layout.traceIds]).toEqual([
      [1, "t1"],
      [2, "t1"],
    ]);
    expect([...layout.consecutive]).toEqual([2]);
  });
}

test("trace fallback stays within a turn and consecutive grouping stops at dates and senders", () => {
  const layout = turnLayout([
    { id: "u1", role: "user", content: "q", created_at: at(0), traceId: "t1" },
    { id: "a1", role: "assistant", content: "A", created_at: at(1) },
    { id: "u2", role: "user", content: "q", created_at: at(2), traceId: "t2" },
    { id: "a2", role: "assistant", content: "B", created_at: at(3) },
    {
      id: "a3",
      role: "assistant",
      content: "C",
      created_at: "2026-10-23T12:00:00Z",
    },
  ]);
  expect([...layout.traceIds]).toEqual([
    [1, "t1"],
    [3, "t2"],
    [4, "t2"],
  ]);
  expect([...layout.consecutive]).toEqual([]);
});

test("a live turn without a final answer still offers its trace", () => {
  const layout = turnLayout(
    [
      { id: "u", role: "user", content: "go", created_at: at(0) },
      {
        id: "a",
        role: "assistant",
        content: "Running it.",
        created_at: at(1),
        tool_calls: [{ name: "bash" }],
      },
    ],
    "live",
  );
  expect([...layout.traceIds]).toEqual([[1, "live"]]);
});
