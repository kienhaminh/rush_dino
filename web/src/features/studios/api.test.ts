import { describe, expect, test } from "bun:test";
import {
  bridgePermissions,
  requestedBridge,
  requestedDomains,
  revisionToReview,
  studioFrameSource,
} from "./api";
import type { StudioRevision } from "./api";

const revision = (network: string[]): StudioRevision => ({
  studioId: "music",
  revision: 2,
  status: "awaiting_approval",
  active: false,
  permissions: { network },
  fileCount: 2,
  byteSize: 10,
  bundleHash: "abc",
  author: "agent:main",
  createdAt: "2026-10-18T00:00:00Z",
});

describe("studios", () => {
  test("requested domains are the ones not yet approved", () => {
    expect(
      requestedDomains(revision(["a.example.com", "cdn.jsdelivr.net"]), {
        network: ["cdn.jsdelivr.net"],
      }),
    ).toEqual(["a.example.com"]);
    expect(requestedDomains(revision([]), { network: ["x.com"] })).toEqual([]);
  });

  test("frame source addresses the revision entry", () => {
    expect(studioFrameSource("music", 3, "k3y_-", "app/index.html")).toBe(
      "/studio-frame/music/3/k3y_-/app/index.html",
    );
  });

  test("the banner reviews the chosen pending revision, else the newest", () => {
    const at = (n: number, status: StudioRevision["status"]) => ({
      ...revision([]),
      revision: n,
      status,
    });
    const revisions = [
      at(4, "ready"),
      at(3, "awaiting_approval"),
      at(2, "awaiting_approval"),
      at(1, "rejected"),
    ];
    expect(revisionToReview(revisions, undefined)?.revision).toBe(3);
    expect(revisionToReview(revisions, 2)?.revision).toBe(2);
    expect(revisionToReview(revisions, 1)?.revision).toBe(3);
    expect(revisionToReview([at(1, "ready")], undefined)).toBeUndefined();
  });

  test("bridge permissions list all asked for, requested only the new ones", () => {
    const both = {
      ...revision([]),
      permissions: { network: [], storage: true, agent: true },
    };
    expect(bridgePermissions(both)).toEqual(["storage", "agent"]);
    expect(bridgePermissions(revision([]))).toEqual([]);
    expect(requestedBridge(both, { network: [], storage: true })).toEqual([
      "agent",
    ]);
  });
});
