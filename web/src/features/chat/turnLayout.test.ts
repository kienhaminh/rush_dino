import { expect, test } from "bun:test";
import { turnLayout } from "./turnLayout";

const at = (s: number) => `2026-10-21T02:10:${String(s).padStart(2, "0")}Z`;

test("a turn's steps head its first reply even when that reply has no trace link", () => {
  const layout = turnLayout([
    { id: "u", role: "user", content: "q", created_at: at(0), traceId: "t1" },
    {
      id: "a",
      role: "assistant",
      content: "A",
      created_at: at(1),
      traceId: null,
    },
    {
      id: "b",
      role: "assistant",
      content: "B",
      created_at: at(2),
      traceId: "t1",
    },
  ]);
  expect([...layout.headers]).toEqual([[1, "t1"]]);
});

test("each turn gets its own header and the run in flight gets none", () => {
  const layout = turnLayout(
    [
      {
        id: "u1",
        role: "user",
        content: "q",
        created_at: at(0),
        traceId: "t1",
      },
      {
        id: "a1",
        role: "assistant",
        content: "A",
        created_at: at(1),
        traceId: "t1",
      },
      {
        id: "u2",
        role: "user",
        content: "q",
        created_at: at(2),
        traceId: "t2",
      },
      {
        id: "a2",
        role: "assistant",
        content: "B",
        created_at: at(3),
        traceId: "t2",
      },
    ],
    "t2",
  );
  expect([...layout.headers]).toEqual([[1, "t1"]]);
});

test("what Dino says before a tool call moves into the steps", () => {
  const layout = turnLayout([
    {
      id: "u",
      role: "user",
      content: "count",
      created_at: at(0),
      traceId: "t1",
    },
    {
      id: "n",
      role: "assistant",
      content: "Let me count them.",
      created_at: at(1),
      traceId: null,
      tool_calls: [{ name: "project" }],
    },
    {
      id: "a",
      role: "assistant",
      content: "You have 1.",
      created_at: at(5),
      traceId: "t1",
    },
  ]);
  expect([...layout.hidden]).toEqual([1]);
  expect([...layout.headers]).toEqual([[2, "t1"]]);
  expect(layout.notes.get(2)).toEqual([
    { id: "n", text: "Let me count them.", at: at(1) },
  ]);
});

test("a turn that ends on its tool call keeps that line as the answer", () => {
  const layout = turnLayout([
    { id: "u", role: "user", content: "go", created_at: at(0), traceId: "t1" },
    {
      id: "n",
      role: "assistant",
      content: "Running it.",
      created_at: at(1),
      traceId: "t1",
      tool_calls: [{ name: "bash" }],
    },
  ]);
  expect(layout.hidden.size).toBe(0);
  expect([...layout.headers]).toEqual([[1, "t1"]]);
});

test("the run in flight keeps its lines for the live steps", () => {
  const layout = turnLayout(
    [
      {
        id: "u",
        role: "user",
        content: "go",
        created_at: at(0),
        traceId: "t1",
      },
      {
        id: "n",
        role: "assistant",
        content: "Checking.",
        created_at: at(1),
        traceId: "t1",
        tool_calls: [{ name: "bash" }],
      },
    ],
    "t1",
  );
  expect([...layout.hidden]).toEqual([1]);
  expect(layout.activeNotes).toEqual([
    { id: "n", text: "Checking.", at: at(1) },
  ]);
});
