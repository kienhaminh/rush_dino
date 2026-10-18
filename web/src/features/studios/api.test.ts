import { describe, expect, test } from "bun:test";
import { requestedBridge, requestedDomains, studioFrameSource } from "./api";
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
    expect(studioFrameSource("music", 3, "app/index.html")).toBe(
      "/studio-frame/music/3/app/index.html",
    );
  });
});
