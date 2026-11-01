import { describe, expect, test } from "bun:test";
import type { HandoffPreflight } from "./api";
import {
  handoffBlockers,
  handoffWarnings,
  isFinal,
  refusalText,
} from "./handoff";

const ready: HandoffPreflight = {
  base_ref: "main",
  checkout_branch: "main",
  checkout_dirty: false,
  worktree_dirty: false,
  stale: false,
  branch_merged: false,
  remote_url: "git@github.com:acme/shop.git",
  gh: "ready",
  pr_url: null,
};

describe("handoffBlockers", () => {
  test("nothing blocks a clean merge into the checked-out base", () => {
    expect(handoffBlockers("merge", ready, "main")).toEqual([]);
  });

  test("a merge needs the base checked out and both trees clean", () => {
    const blockers = handoffBlockers(
      "merge",
      {
        ...ready,
        checkout_branch: "feature",
        checkout_dirty: true,
        worktree_dirty: true,
      },
      "main",
    );
    expect(blockers).toHaveLength(3);
    expect(blockers[0]).toContain("Check out main");
  });

  test("a pull request needs a remote and a signed-in gh, unless one exists", () => {
    const missing = { ...ready, remote_url: null, gh: "signed_out" as const };
    expect(handoffBlockers("pull_request", missing, "main")).toHaveLength(2);
    expect(
      handoffBlockers(
        "pull_request",
        { ...missing, pr_url: "https://x/pull/1" },
        "main",
      ),
    ).toEqual([]);
    expect(
      handoffBlockers("pull_request", { ...ready, gh: "missing" }, "main"),
    ).toEqual([]);
  });

  test("a detached base must be chosen except to discard", () => {
    expect(handoffBlockers("pull_request", ready, "")).toContain(
      "Choose the branch to hand off to.",
    );
    expect(handoffBlockers("discard", ready, "")).toEqual([]);
  });
});

describe("handoffWarnings", () => {
  test("stale prototypes and uncommitted changes are called out", () => {
    const dirty = { ...ready, stale: true, worktree_dirty: true };
    expect(handoffWarnings("discard", dirty)).toHaveLength(2);
    expect(handoffWarnings("merge", ready)).toEqual([]);
  });
});

test("final states and refusal text", () => {
  expect(isFinal({ state: "handed_off" })).toBe(true);
  expect(isFinal({ state: "stopped" })).toBe(false);
  expect(refusalText("checkout_dirty: commit first")).toBe("commit first");
});
