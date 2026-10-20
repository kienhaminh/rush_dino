import { describe, expect, test } from "bun:test";
import { entryScript, reloadIfRebuilt } from "./buildFreshness";

const page = (entry: string) =>
  `<head><script type="module" crossorigin src="${entry}"></script></head>`;

describe("build freshness", () => {
  test("reads the module entry of a built page", () => {
    expect(entryScript(page("/assets/index-A.js"))).toBe("/assets/index-A.js");
    expect(entryScript("<title>RushDino</title>")).toBeNull();
  });

  test("reloads only when the served build differs from the running one", async () => {
    let reloads = 0;
    const reload = () => void reloads++;
    const served = (entry: string) => async () => page(entry);

    expect(
      await reloadIfRebuilt(
        "/assets/index-A.js",
        served("/assets/index-A.js"),
        reload,
      ),
    ).toBe(false);
    expect(
      await reloadIfRebuilt(
        "/assets/index-A.js",
        served("/assets/index-B.js"),
        reload,
      ),
    ).toBe(true);
    expect(reloads).toBe(1);
  });

  test("stays put when the page cannot be read or the build is unknown", async () => {
    let reloads = 0;
    const reload = () => void reloads++;
    const offline = async () => Promise.reject(new Error("offline"));

    expect(await reloadIfRebuilt("/assets/index-A.js", offline, reload)).toBe(
      false,
    );
    expect(
      await reloadIfRebuilt(
        null,
        async () => page("/assets/index-B.js"),
        reload,
      ),
    ).toBe(false);
    expect(reloads).toBe(0);
  });
});
