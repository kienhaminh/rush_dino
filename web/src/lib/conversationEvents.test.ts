import { afterEach, expect, test } from "bun:test";
import { watchConversationChanges } from "./conversationEvents";

const realFetch = globalThis.fetch;
afterEach(() => {
  globalThis.fetch = realFetch;
});

test("SSE ignores heartbeats, handles split frames, reconnects read-only and cancels its reader", async () => {
  const abort = new AbortController();
  const requests: { path: string; options: RequestInit }[] = [];
  const connections: boolean[] = [];
  let notifications = 0;
  let cancelled = false;
  globalThis.fetch = (async (path: string, options: RequestInit) => {
    requests.push({ path, options });
    const first = requests.length === 1;
    const bytes = new TextEncoder().encode(
      first
        ? ": 心跳\r\n\r\nevent: ignored\ndata: {}\n\nevent: changed\r\ndata: {}\r\n\r\nevent: changed\rdata: {}\r\revent: changed\ndata: {}\n\nevent: changed\ndata: unfinished"
        : "event: changed\ndata: {}\n\n",
    );
    let position = 0;
    return new Response(
      new ReadableStream<Uint8Array>({
        pull(controller) {
          if (position < bytes.length)
            controller.enqueue(bytes.slice(position, ++position));
          else if (first) controller.close();
        },
        cancel() {
          cancelled = true;
        },
      }),
      { headers: { "content-type": "text/event-stream; charset=utf-8" } },
    );
  }) as typeof fetch;
  const running = watchConversationChanges(
    abort.signal,
    () => {
      notifications++;
      if (requests.length === 2) abort.abort();
    },
    (connected) => connections.push(connected),
  );
  try {
    await running;
    expect(notifications).toBe(4);
    expect(connections).toEqual([true, false, true, false]);
    expect(cancelled).toBe(true);
    expect(requests).toHaveLength(2);
    for (const request of requests) {
      expect(request.path).toBe("/api/conversations/desktop/events");
      expect(request.options.method ?? "GET").toBe("GET");
      expect(request.options.credentials).toBe("omit");
      expect(request.options.redirect).toBe("error");
      expect(request.options.headers).toMatchObject({
        Accept: "text/event-stream",
      });
      expect(request.options.body).toBeUndefined();
    }
  } finally {
    abort.abort();
    await running;
  }
}, 5000);
