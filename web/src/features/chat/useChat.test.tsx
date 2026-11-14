import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
const realFetch = globalThis.fetch;
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { useChat } = await import("./useChat");
import type { Message } from "./api";

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;
afterAll(() => {
  globalThis.fetch = realFetch;
  GlobalRegistrator.unregister();
});

test("chat merges ordered deltas with concurrent history, retries without losing its cursor, and resyncs after reset", async () => {
  const display = (
    id: string,
    position: string,
    content = "same text",
    stream = 0,
  ) => ({
    message: {
      id,
      role: "assistant",
      content,
      created_at: "2026-11-14T10:00:00Z",
    } satisfies Message,
    order: { createdAtText: "2026-11-14T10:00:00.000000Z", stream, position },
  });
  const state = {
    activeRun: null,
    pendingInputRequests: [],
    latestMetrics: null,
    epochId: null,
  };
  const requests: string[] = [];
  let delta = 0;
  let fail = false;
  let reset = false;
  let snapshots = 0;
  let pageDone!: (value: Response) => void;
  let events!: ReadableStreamDefaultController<Uint8Array>;
  let eventsCancelled = false;
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const path = String(input);
    requests.push(path);
    let body: unknown = { items: [] };
    if (path === "/api/conversations/desktop/events") {
      return new Response(
        new ReadableStream<Uint8Array>({
          start(controller) {
            events = controller;
          },
          cancel() {
            eventsCancelled = true;
          },
        }),
        { headers: { "content-type": "text/event-stream" } },
      );
    } else if (path === "/api/conversations/desktop/updates") {
      snapshots++;
      body = {
        kind: "snapshot",
        id: "desktop",
        cursor: reset ? "reset" : "s0",
        messages: reset
          ? []
          : [
              display("large", "9007199254740994"),
              display("notification:p", "1", "same text", 1),
            ],
        olderCursor: reset ? null : "page1",
        state,
      };
    } else if (path.startsWith("/api/conversations/desktop/updates?")) {
      if (fail) throw new TypeError("Failed to fetch");
      if (reset)
        return new Response(
          JSON.stringify({ code: "conversation_resync_required" }),
          { status: 409 },
        );
      delta++;
      body = {
        kind: "delta",
        cursor: `s${delta}`,
        upserts: [
          display("large", "9007199254740994", "trace enriched"),
          display("canonical", "9007199254740993"),
        ],
        removedMessageIds: ["notification:p"],
        runUpserts: [],
        removedRunIds: [],
        state: {
          ...state,
          pendingInputRequests: [
            {
              requestId: "q",
              payload: { spec: { title: "Question", fields: [] } },
            },
          ],
        },
      };
    } else if (path.startsWith("/api/conversations/desktop/messages?")) {
      return await new Promise<Response>((resolve) => {
        pageDone = resolve;
      });
    } else if (path === "/api/profiles") body = [];
    else if (path === "/api/config") body = { agent: {} };
    return new Response(JSON.stringify(body));
  }) as typeof fetch;
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  let chat!: ReturnType<typeof useChat>;
  function Probe() {
    chat = useChat();
    return (
      <output>
        {JSON.stringify({
          data: chat.conversation.data,
          error: chat.conversation.isError,
          pending: chat.history.isPending,
        })}
      </output>
    );
  }
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const settle = async (check: () => boolean) => {
    for (let i = 0; i < 100; i++) {
      if (check()) return;
      await act(() => new Promise((resolve) => setTimeout(resolve, 0)));
    }
    throw new Error("Chat did not settle");
  };
  const refresh = () =>
    act(async () => {
      await chat.conversation.refetch();
    });
  try {
    await act(async () =>
      root.render(
        <QueryClientProvider client={client}>
          <Probe />
        </QueryClientProvider>,
      ),
    );
    await settle(() => !chat.conversation.isPending);
    expect(requests).toContain("/api/conversations/desktop/updates");
    expect(chat.conversation.data?.messages.map((m) => m.id)).toEqual([
      "large",
      "notification:p",
    ]);
    // Older pages must not overwrite a newer cursor or reinsert a removed bubble.
    await act(async () => {
      chat.history.mutate();
    });
    await settle(() => !!pageDone && chat.history.isPending);
    await act(async () =>
      events.enqueue(new TextEncoder().encode("event: changed\ndata: {}\n\n")),
    );
    await settle(
      () =>
        chat.conversation.data?.messages.some((m) => m.id === "canonical") ===
        true,
    );
    await act(async () =>
      pageDone(
        new Response(
          JSON.stringify({
            messages: [
              display("older", "1"),
              display("large", "9007199254740994"),
              display("notification:p", "1", "same text", 1),
            ],
            olderCursor: "page2",
          }),
        ),
      ),
    );
    await settle(
      () =>
        !chat.history.isPending &&
        chat.conversation.data?.messages.some((m) => m.id === "older") === true,
    );
    expect(
      chat.conversation.data?.messages.map((m) => [m.id, m.content]),
    ).toEqual([
      ["older", "same text"],
      ["canonical", "same text"],
      ["large", "trace enriched"],
    ]);
    expect(
      chat.conversation.data?.pendingInputRequests.map((r) => r.requestId),
    ).toEqual(["q"]);
    fail = true;
    await refresh();
    await settle(() => chat.conversation.isError);
    expect(chat.conversation.isError).toBe(true);
    expect(chat.conversation.data?.messages).toHaveLength(3);
    fail = false;
    await refresh();
    expect(requests.filter((p) => p.endsWith("cursor=s1"))).toHaveLength(2);
    expect(snapshots).toBe(1);
    await act(async () => {
      chat.history.mutate();
    });
    await settle(() => chat.history.isPending);
    reset = true;
    await refresh();
    await settle(() => chat.conversation.data?.messages.length === 0);
    await act(async () =>
      pageDone(
        new Response(
          JSON.stringify({
            messages: [display("stale", "0")],
            olderCursor: null,
          }),
        ),
      ),
    );
    await settle(() => !chat.history.isPending);
    expect(chat.conversation.data?.messages).toEqual([]);
    expect(chat.conversation.data?.pendingInputRequests).toEqual([]);
    expect(snapshots).toBe(2);
    expect(requests).not.toContain("/api/conversations/desktop");
  } finally {
    await act(async () => root.unmount());
    expect(eventsCancelled).toBe(true);
    client.clear();
    host.remove();
  }
});
