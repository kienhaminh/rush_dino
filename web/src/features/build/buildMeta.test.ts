import { expect, test } from "bun:test";
import {
  clockTime,
  diskSize,
  operatorText,
  pullRequestFacts,
  resultEntryId,
  sessionTitleFromPrompt,
  workItemsDone,
} from "./buildMeta";
import type { BotTask } from "@/features/board/api";
import type { BuildPullRequest } from "./api";
import type { TimelineEntry } from "@/components/spaces/BuildMissionFeed";

test("clockTime shows the time today and adds the day otherwise", () => {
  const now = new Date(2026, 10, 27, 15, 0);
  expect(clockTime(new Date(2026, 10, 27, 9, 5).toISOString(), now)).toBe(
    "09:05",
  );
  const earlier = clockTime(new Date(2026, 10, 26, 14, 2).toISOString(), now);
  expect(earlier).toContain("14:02");
  expect(earlier).toContain("26");
  expect(clockTime("not a date", now)).toBe("not a date");
});

test("sessionTitleFromPrompt uses the first non-empty line", () => {
  expect(sessionTitleFromPrompt("\n  Fix login  \nmore")).toBe("Fix login");
  expect(sessionTitleFromPrompt("   ")).toBe("New build session");
});

test("operatorText drops only the leading Build Session header", () => {
  expect(
    operatorText("[Build Session: s1 | Project: p | Branch: b]\n\nFix login"),
  ).toBe("Fix login");
  expect(operatorText("Fix [Build Session: x]\n\nlogin")).toBe(
    "Fix [Build Session: x]\n\nlogin",
  );
});

test("diskSize reads as a short size", () => {
  expect(diskSize(0)).toBe("0 B");
  expect(diskSize(512)).toBe("512 B");
  expect(diskSize(3.4 * 1024 * 1024)).toBe("3.4 MB");
  expect(diskSize(12 * 1024 ** 3)).toBe("12 GB");
});

const chat = (id: string, role: "user" | "assistant"): TimelineEntry => ({
  kind: "chat",
  id,
  createdAt: "",
  message: { id, role, content: "", created_at: "" } as never,
});
const peer = (id: string): TimelineEntry => ({
  kind: "peer",
  id,
  createdAt: "",
  message: { id } as never,
});

test("resultEntryId picks Dino's last reply after the team's posts, once idle", () => {
  const done = [chat("u1", "user"), peer("p1"), chat("a1", "assistant")];
  expect(resultEntryId(done, false)).toBe("a1");
  // Still working, no team posts before it, or a later message: no result yet.
  expect(resultEntryId(done, true)).toBeNull();
  expect(
    resultEntryId([chat("u1", "user"), chat("a1", "assistant")], false),
  ).toBeNull();
  expect(resultEntryId([...done, chat("u2", "user")], false)).toBeNull();
  expect(resultEntryId([chat("u1", "user"), peer("p1")], false)).toBeNull();
});

test("workItemsDone counts the cards in Done", () => {
  const task = (status: BotTask["status"]) => ({ status }) as BotTask;
  expect(workItemsDone([task("done"), task("review"), task("done")])).toBe(2);
  expect(workItemsDone([])).toBe(0);
});

test("pullRequestFacts sums up the pull request, its checks and reviews", () => {
  const pr = (patch: Partial<BuildPullRequest>): BuildPullRequest => ({
    number: 491,
    title: "Fix",
    state: "open",
    isDraft: false,
    mergeable: "mergeable",
    mergeState: "clean",
    headBranch: "fix/a",
    baseBranch: "dev",
    checks: [],
    reviews: [],
    ...patch,
  });
  const check = (result: BuildPullRequest["checks"][number]["result"]) => ({
    name: "c",
    result,
  });
  expect(
    pullRequestFacts(
      pr({
        checks: [check("passed"), check("passed")],
        reviews: [{ author: "t", state: "approved" }],
      }),
    ),
  ).toEqual([
    { label: "PR #491 · fix/a → dev", tone: "idle" },
    { label: "Checks passed", tone: "done" },
    { label: "Approved", tone: "done" },
  ]);
  expect(
    pullRequestFacts(
      pr({
        checks: [check("passed"), check("failed")],
        reviews: [
          { author: "t", state: "approved" },
          { author: "r", state: "changes_requested" },
        ],
      }),
    ).slice(1),
  ).toEqual([
    { label: "1 check failed", tone: "failed" },
    { label: "Changes requested", tone: "failed" },
  ]);
  expect(
    pullRequestFacts(pr({ checks: [check("passed"), check("pending")] })).slice(
      1,
    ),
  ).toEqual([{ label: "1/2 checks passed", tone: "running" }]);
});
