import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";
import type { Channel, ChannelMessage } from "./api";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter } = await import("react-router-dom");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { ChannelsPage } = await import("./ChannelsPage");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

async function settle() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 25));
  });
}

type Call = { url: string; method: string; body?: string };

async function mount(channels: Channel[], messages: ChannelMessage[] = []) {
  const originalFetch = globalThis.fetch;
  const calls: Call[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    const body = typeof init?.body === "string" ? init.body : undefined;
    calls.push({ url, method, body });
    if (url === "/api/channels" && method === "GET") {
      return Response.json(channels);
    }
    if (url.endsWith("/messages")) return Response.json(messages);
    if (method === "PATCH") return Response.json(channels[0]);
    return Response.json({});
  }) as typeof fetch;

  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  await act(async () => {
    root.render(
      <QueryClientProvider client={client}>
        <MemoryRouter>
          <ChannelsPage />
        </MemoryRouter>
      </QueryClientProvider>,
    );
  });
  await settle();
  return {
    container,
    calls,
    cleanup: () => {
      act(() => root.unmount());
      container.remove();
      client.clear();
      globalThis.fetch = originalFetch;
    },
  };
}

const groupChannel: Channel = {
  id: "ch-1",
  platform: "telegram",
  externalChatId: "-100",
  externalThreadId: "",
  kind: "group",
  title: "Acme customers",
  state: "pending",
  notes: "",
  conversationId: "channel-ch-1",
  createdAt: "2026-11-29T09:00:00Z",
  updatedAt: "2026-11-29T09:00:00Z",
  seats: [
    {
      botId: "main",
      botName: "Dino",
      role: "lead",
      accountUsername: "dino_bot",
    },
  ],
  lastMessageAt: "2026-11-29T09:00:00Z",
  messageCount: 1,
};

test("an empty list explains how chats arrive", async () => {
  const view = await mount([]);
  try {
    expect(view.container.textContent).toContain("No outside chats yet");
  } finally {
    view.cleanup();
  }
});

test("a pending group shows its lead bot, the review notice and the transcript", async () => {
  const view = await mount(
    [groupChannel],
    [
      {
        id: "m-1",
        direction: "in",
        senderUserId: "42",
        senderName: "Lan",
        senderRole: "customer",
        text: "Hello, is anyone there?",
        state: "received",
        createdAt: "2026-11-29T09:00:00Z",
      },
      {
        id: "m-2",
        direction: "in",
        senderUserId: "43",
        senderName: "Spam",
        text: "ignored",
        state: "skipped",
        createdAt: "2026-11-29T09:01:00Z",
      },
    ],
  );
  try {
    const text = view.container.textContent ?? "";
    expect(text).toContain("Acme customers");
    expect(text).toContain("Nobody answers here yet");
    expect(text).toContain("@dino_bot");
    expect(text).toContain("Hello, is anyone there?");
    expect(text).not.toContain("ignored");
  } finally {
    view.cleanup();
  }
});

test("saving notes patches the channel", async () => {
  const view = await mount([{ ...groupChannel, state: "active" }]);
  try {
    const textarea =
      view.container.querySelector<HTMLTextAreaElement>("#notes-ch-1")!;
    await act(async () => {
      const setter = Object.getOwnPropertyDescriptor(
        HTMLTextAreaElement.prototype,
        "value",
      )!.set!;
      setter.call(textarea, "Reply in English.");
      textarea.dispatchEvent(new Event("input", { bubbles: true }));
    });
    const save = Array.from(
      view.container.querySelectorAll<HTMLButtonElement>("button"),
    ).find((button) => button.textContent?.trim() === "Save notes")!;
    expect(save.disabled).toBe(false);
    await act(async () => save.click());
    await settle();
    const patch = view.calls.find((call) => call.method === "PATCH");
    expect(patch?.url).toBe("/api/channels/ch-1");
    expect(JSON.parse(patch!.body!)).toEqual({ notes: "Reply in English." });
  } finally {
    view.cleanup();
  }
});
