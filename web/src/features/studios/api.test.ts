import { afterEach, describe, expect, test } from "bun:test";
import {
  bridgePermissions,
  requestedBridge,
  requestedDomains,
  revisionToReview,
  studioFrameSource,
  studiosApi,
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

  test("project files widen from none to read to readwrite", () => {
    const asking = (projectFiles?: "read" | "readwrite") => ({
      ...revision([]),
      permissions: { network: [], projectFiles },
    });
    expect(requestedBridge(asking("read"), { network: [] })).toEqual([
      "projectFilesRead",
    ]);
    expect(
      requestedBridge(asking("readwrite"), {
        network: [],
        projectFiles: "read",
      }),
    ).toEqual(["projectFilesReadWrite"]);
    expect(
      requestedBridge(asking("read"), {
        network: [],
        projectFiles: "readwrite",
      }),
    ).toEqual([]);
    expect(requestedBridge(asking(), { network: [] })).toEqual([]);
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

describe("project file writes", () => {
  const realFetch = globalThis.fetch;
  afterEach(() => {
    globalThis.fetch = realFetch;
  });

  test("send the content raw with the revision and base digest", async () => {
    const calls: [string, RequestInit][] = [];
    globalThis.fetch = (async (url: string, init: RequestInit) => {
      calls.push([url, init]);
      return new Response("{}", { status: 200 });
    }) as unknown as typeof fetch;
    const base = "a".repeat(64);
    await studiosApi.projectFileWrite("music", "c1", 2, "notes/a b.md", "x");
    await studiosApi.projectFileWrite("music", "c1", 2, "a.md", "y", base);
    expect(calls[0][0]).toEndWith("/files/notes/a%20b.md?revision=2");
    expect(calls[0][1].body).toBe("x");
    expect(calls[1][0]).toEndWith(`/files/a.md?revision=2&baseDigest=${base}`);
  });
});
