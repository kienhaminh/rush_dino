import { expect, test } from "bun:test";
import type { DerivedRecord, DreamChange, PinnedInstruction } from "./api";
import { changeView, pinLine, sortJournal } from "./learning-model";

function change(overrides: Partial<DreamChange>): DreamChange {
  return {
    id: "c1",
    dreamId: "d1",
    scope: "global",
    operation: "add",
    recordId: "r1",
    inputs: [],
    baseVersion: 0,
    text: null,
    detail: {},
    evidence: [],
    status: "proposed",
    reason: null,
    createdAt: "2026-10-31T00:00:00Z",
    decidedAt: null,
    gate: "approval",
    gateReason: null,
    undoneAt: null,
    ...overrides,
  };
}

function record(overrides: Partial<DerivedRecord>): DerivedRecord {
  return {
    id: "r1",
    scope: "global",
    kind: "guidance",
    text: "When writing commit messages, never use emoji.",
    status: "active",
    version: 1,
    ...overrides,
  };
}

function records(...items: DerivedRecord[]) {
  return new Map(items.map((item) => [item.id, item]));
}

test("sorts the journal into proposals, waiting items and decided changes", () => {
  const sorted = sortJournal([
    change({ id: "p", status: "proposed" }),
    change({ id: "w", status: "waiting" }),
    change({ id: "a", status: "applied" }),
    change({ id: "x", status: "expired" }),
    change({ id: "l", status: "logged", operation: "flag_conflict" }),
    change({ id: "d", status: "dropped" }),
    change({ id: "e", status: "applied", operation: "attach" }),
  ]);
  expect(sorted.proposed.map((item) => item.id)).toEqual(["p"]);
  expect(sorted.waiting.map((item) => item.id)).toEqual(["w"]);
  expect(sorted.decided.map((item) => item.id)).toEqual(["a", "x"]);
});

test("a new Guidance proposal shows why it waits and its test examples", () => {
  const view = changeView(
    change({
      text: "When writing summaries, write them in English.",
      gateReason: "Guidance for Main reaches beyond one Project",
      detail: {
        comprehension: [
          { episode: "Summarize the standup", expected: true, applies: true },
          {
            episode: "Translate the note into French",
            expected: false,
            applies: false,
          },
        ],
      },
    }),
    records(record({ status: "proposed", text: "draft" })),
    {},
  );
  expect(view.kind).toBe("New guidance");
  expect(view.text).toBe("When writing summaries, write them in English.");
  expect(view.note).toBe("Guidance for Main reaches beyond one Project");
  expect(view.appliesTo).toEqual(["Summarize the standup"]);
  expect(view.notFor).toEqual(["Translate the note into French"]);
  expect(view.was).toBeNull();
});

test("a proposed rephrase quotes the wording it replaces", () => {
  const view = changeView(
    change({
      operation: "rephrase",
      text: "When writing commit messages, never use emoji or decorative symbols.",
    }),
    records(record({})),
    {},
  );
  expect(view.kind).toBe("Rephrase guidance");
  expect(view.was).toBe("When writing commit messages, never use emoji.");
});

test("a retire shows the record it retires and the dream's reason", () => {
  const view = changeView(
    change({
      operation: "retire",
      reason: "The user said they replaced the laptop.",
    }),
    records(
      record({ kind: "memory", text: "The user's laptop is a ThinkPad." }),
    ),
    {},
  );
  expect(view.kind).toBe("Retire memory");
  expect(view.text).toBe("The user's laptop is a ThinkPad.");
  expect(view.note).toBe("The user said they replaced the laptop.");
});

test("a measured retire reports compliance", () => {
  const view = changeView(
    change({
      operation: "retire",
      reason: "low compliance",
      detail: {
        measured: {
          opportunities: 6,
          complied: 1,
          harmed: 0,
          flagged: 0,
          verdict: "low_compliance",
        },
      },
    }),
    records(record({ text: "When reviewing a PR, list the files first." })),
    {},
  );
  expect(view.kind).toBe("Retire guidance");
  expect(view.note).toBe("Low compliance: followed on 1 of 6 opportunities");
});

test("a decided change shows its outcome, decision reason and effect", () => {
  const applied = changeView(
    change({ status: "applied", text: "When committing, run cargo fmt." }),
    records(record({})),
    {
      r1: {
        opportunities: 8,
        complied: 7,
        harmed: 0,
        flagged: 0,
        verdict: "measured",
      },
    },
  );
  expect(applied.outcome).toBe("Applied");
  expect(applied.note).toBe("Followed on 7 of 8 opportunities");
  expect(applied.canUndo).toBe(true);

  const undone = changeView(
    change({
      status: "undone",
      reason: "wrong",
      undoneAt: "2026-10-31T01:00:00Z",
    }),
    records(record({ kind: "memory", text: "Works on macOS only." })),
    {},
  );
  expect(undone.kind).toBe("New memory");
  expect(undone.text).toBe("Works on macOS only.");
  expect(undone.outcome).toBe("Undone");
  expect(undone.note).toBe("Reason: Wrong");
  expect(undone.canUndo).toBe(false);

  const expired = changeView(
    change({ status: "expired", reason: "not_now" }),
    records(record({})),
    {},
  );
  expect(expired.outcome).toBe("Expired");
  expect(expired.note).toBe("Reason: Not now");
});

test("a library change without a record shows its document path", () => {
  const view = changeView(
    change({
      operation: "mark_outdated",
      recordId: null,
      detail: { root: "library", path: "notes/setup.md" },
    }),
    records(),
    {},
  );
  expect(view.kind).toBe("Mark outdated");
  expect(view.text).toBe("notes/setup.md");
});

function pin(overrides: Partial<PinnedInstruction>): PinnedInstruction {
  return {
    id: "p1",
    projectId: null,
    text: "Keep commit messages under 72 characters.",
    subject: "user",
    attribute: "commit message style",
    createdAt: "2026-10-31T00:00:00Z",
    updatedAt: "2026-10-31T00:00:00Z",
    delivered: true,
    crowdedOutIn: [],
    ...overrides,
  };
}

test("a pin line names its scope, attribute and delivery", () => {
  const names = new Map([["proj-1", "RushDino"]]);
  expect(pinLine(pin({}), names)).toBe("Everywhere · commit message style");
  expect(pinLine(pin({ delivered: false }), names)).toBe(
    "Everywhere · commit message style · Over budget in Main, not sent",
  );
  expect(pinLine(pin({ crowdedOutIn: ["proj-1"] }), names)).toBe(
    "Everywhere · commit message style · Not sent in RushDino",
  );
  expect(
    pinLine(pin({ projectId: "proj-1", attribute: "commit checks" }), names),
  ).toBe("RushDino · commit checks");
  expect(pinLine(pin({ projectId: "proj-1", delivered: false }), names)).toBe(
    "RushDino · commit message style · Over budget in its Project, not sent",
  );
  expect(pinLine(pin({ projectId: "gone", attribute: "" }), names)).toBe(
    "A Project",
  );
});
