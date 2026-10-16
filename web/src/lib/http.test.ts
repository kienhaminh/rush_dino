import { afterEach, describe, expect, test } from "bun:test";
import { ApiError, request } from "./http";

const realFetch = globalThis.fetch;
afterEach(() => {
  globalThis.fetch = realFetch;
});

const respond = (status: number, body: string) => {
  globalThis.fetch = (async () =>
    new Response(body, { status })) as unknown as typeof fetch;
};

describe("request errors", () => {
  test("turns a stored error code into words a person can act on", async () => {
    respond(409, JSON.stringify({ error: "child_recovery_required" }));
    const error = await request("/api/tasks/t/resume").catch((e) => e);
    expect(error).toBeInstanceOf(ApiError);
    expect(error.status).toBe(409);
    expect(error.message).toStartWith("A Workflow in this Task");
  });

  test("keeps other messages and falls back to the status", async () => {
    respond(400, JSON.stringify({ error: { message: "Bad model" } }));
    expect((await request("/x").catch((e) => e)).message).toBe("Bad model");
    respond(502, "");
    expect((await request("/x").catch((e) => e)).message).toBe(
      "Request failed (502)",
    );
  });
});
