import { afterAll, afterEach, expect, test } from "bun:test";
import { GlobalRegistrator } from "@happy-dom/global-registrator";
import {
  captureBrowserSession,
  sessionHeaders,
  dictationProtocols,
} from "./browserSession";
import { request } from "./http";

GlobalRegistrator.register({ url: "http://localhost:5183/" });
const realFetch = globalThis.fetch;
afterAll(() => GlobalRegistrator.unregister());
afterEach(() => {
  globalThis.fetch = realFetch;
  localStorage.clear();
  history.replaceState(null, "", "/");
});

test("captures the launch fragment before canonicalization and persists across page loads", () => {
  history.replaceState(
    null,
    "",
    "/tasks?view=all#rushdino-session=fixture-session",
  );
  captureBrowserSession();
  expect(location.hash).toBe("");
  expect(location.pathname + location.search).toBe("/tasks?view=all");
  captureBrowserSession();
  expect(sessionHeaders("/api/tasks")).toEqual({
    "x-rushdino-session": "fixture-session",
  });
  expect(dictationProtocols()).toEqual(["rushdino-session.fixture-session"]);
});

test("never attaches the session to another origin or a non-API target", () => {
  localStorage.setItem("rushdino.browser-session", "fixture-session");
  for (const path of [
    "http://localhost:9999/api/tasks",
    "https://evil.test/api/tasks",
    "//evil.test/api/tasks",
    "/assets/app.js",
    "/studio-frame/a/1/key/index.html",
  ])
    expect(sessionHeaders(path)).toEqual({});
  expect(sessionHeaders(new URL("/api/tasks", location.href).href)).toEqual({
    "x-rushdino-session": "fixture-session",
  });
});

test("leaves ordinary fragments alone and sends no credentials without a session", () => {
  history.replaceState(null, "", "/tasks#details");
  captureBrowserSession();
  expect(location.hash).toBe("#details");
  expect(sessionHeaders("/api/tasks")).toEqual({});
  expect(dictationProtocols()).toEqual([]);
});

test("central HTTP adds auth only for this origin and refuses redirect forwarding and cookies", async () => {
  localStorage.setItem("rushdino.browser-session", "fixture-session");
  const sent: RequestInit[] = [];
  globalThis.fetch = (async (_input: unknown, init: RequestInit) => {
    sent.push(init);
    return Response.json({});
  }) as typeof fetch;
  await request("/api/tasks", { method: "POST", body: { title: "test" } });
  await request("http://localhost:9999/api/tasks");
  await request("/assets/app.js");
  expect(new Headers(sent[0].headers).get("x-rushdino-session")).toBe(
    "fixture-session",
  );
  expect(new Headers(sent[0].headers).get("Content-Type")).toBe(
    "application/json",
  );
  expect(new Headers(sent[1].headers).has("x-rushdino-session")).toBe(false);
  expect(new Headers(sent[2].headers).has("x-rushdino-session")).toBe(false);
  for (const init of sent) {
    expect(init.credentials).toBe("omit");
    expect(init.redirect).toBe("error");
  }
});
