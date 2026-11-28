import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter, Route, Routes } = await import("react-router-dom");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { DesignSpacePage } = await import("./DesignSpacePage");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

async function waitFor(check: () => boolean) {
  for (let i = 0; i < 40 && !check(); i++) {
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 25));
    });
  }
}

function json(body: unknown) {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { "Content-Type": "application/json" },
  });
}

const FILE = {
  id: "f1",
  name: "Landing page",
  path: "/Users/me/Designs/landing",
  conversationId: "conv-1",
  missionId: "design-f1",
  createdAt: "2026-11-28T00:00:00Z",
  updatedAt: "2026-11-28T00:00:00Z",
};

test("DesignSpacePage draws the page's frames without running them and sends the selection with a message", async () => {
  const originalFetch = globalThis.fetch;
  const originalCreate = URL.createObjectURL;
  URL.createObjectURL = () => "blob:frame";
  URL.revokeObjectURL = () => undefined;
  const posts: { url: string; body: unknown }[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    if (method === "POST") {
      posts.push({ url, body: JSON.parse(String(init?.body)) });
      return json({
        file: FILE,
        run: {
          id: "run-1",
          state: "queued",
          title: "",
          error: null,
          model: "",
        },
      });
    }
    if (url === "/api/spaces") {
      return json([
        {
          id: "design",
          description: "",
          installed: true,
          enabled: true,
          screens: [],
          error: null,
        },
      ]);
    }
    if (url === "/api/spaces/design/files") return json({ items: [FILE] });
    if (url === "/api/spaces/design/files/f1") {
      return json({
        file: FILE,
        pages: [
          {
            folder: "Landing",
            name: "Landing",
            frames: [
              {
                path: "Landing/Hero A.svg",
                page: "Landing",
                name: "Hero A",
                kind: "svg",
                bytes: 100,
              },
              {
                path: "Landing/Hero B.html",
                page: "Landing",
                name: "Hero B",
                kind: "html",
                bytes: 100,
              },
            ],
          },
          { folder: "Onboarding", name: "Onboarding", frames: [] },
        ],
      });
    }
    if (
      url.startsWith(
        "/api/spaces/design/files/f1/frame?path=Landing%2FHero%20A.svg",
      )
    ) {
      return json({
        content:
          '<svg xmlns="http://www.w3.org/2000/svg" width="620" height="480"><rect data-name="Product shot" x="10" y="20" width="300" height="200" fill="#126fd4"/></svg>',
      });
    }
    if (
      url.startsWith(
        "/api/spaces/design/files/f1/frame?path=Landing%2FHero%20B.html",
      )
    ) {
      return json({
        content:
          '<html><head><meta name="frame-size" content="1440x720"></head><body><h1 id="Headline">Bots that ship</h1><script>window.ran = 1</script></body></html>',
      });
    }
    if (url.startsWith("/api/conversations/conv-1/updates")) {
      return json({
        kind: "snapshot",
        cursor: "c",
        olderCursor: null,
        messages: [
          {
            message: {
              id: "m1",
              role: "user",
              content:
                "[Design file: Landing page | Folder: /d | Page: Landing | Frame: Hero A | Mission: design-f1]\n\nMake another hero",
              created_at: "2026-11-28T00:00:00Z",
            },
            order: { createdAtText: "", stream: 0, position: "0" },
          },
          {
            message: {
              id: "m2",
              role: "assistant",
              content: "Drew Hero B.",
              created_at: "2026-11-28T00:00:01Z",
              tool_calls: [{ name: "write" }],
            },
            order: { createdAtText: "", stream: 0, position: "1" },
          },
        ],
        state: { activeRun: null, pendingInputRequests: [] },
      });
    }
    if (url === "/api/agents/main") {
      return json({
        id: "main",
        name: "Dino",
        description: "",
        emoji: "",
        workspace: "",
      });
    }
    return new Response("{}", { status: 404 });
  }) as typeof fetch;

  const host = document.createElement("div");
  document.body.appendChild(host);
  const root = createRoot(host);
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  try {
    await act(async () => {
      root.render(
        <QueryClientProvider client={client}>
          <MemoryRouter initialEntries={["/spaces/design"]}>
            <Routes>
              <Route path="/spaces/design" element={<DesignSpacePage />} />
              <Route
                path="/spaces/design/:fileId"
                element={<DesignSpacePage />}
              />
            </Routes>
          </MemoryRouter>
        </QueryClientProvider>,
      );
    });
    await waitFor(() => Boolean(host.textContent?.includes("Product shot")));

    // Pages list, layers parsed from the markup, the chat without the header.
    expect(host.querySelector('[aria-label="Pages"]')?.textContent).toContain(
      "Onboarding",
    );
    expect(host.textContent).toContain("Product shot");
    expect(host.textContent).toContain("Headline");
    expect(host.textContent).toContain("Make another hero");
    expect(host.textContent).not.toContain("[Design file:");
    expect(host.textContent).toContain("Write");

    // Frames never run code: SVG as an image, HTML sandboxed without scripts.
    const iframe = host.querySelector("iframe");
    expect(iframe?.getAttribute("sandbox")).toBe("");
    expect(host.querySelector('img[alt="Hero A"]')).not.toBeNull();

    // Selecting a layer shows its declared attributes.
    const layerButton = Array.from(host.querySelectorAll("button")).find(
      (el) => el.textContent === "Product shot",
    );
    await act(async () => layerButton?.click());
    expect(host.querySelector('[aria-label="W"]')?.textContent).toContain(
      "300",
    );
    expect(host.querySelector('[aria-label="Fill"]')?.textContent).toContain(
      "#126fd4",
    );

    const textarea = host.querySelector("textarea")!;
    await act(async () => {
      const setter = Object.getOwnPropertyDescriptor(
        HTMLTextAreaElement.prototype,
        "value",
      )!.set!;
      setter.call(textarea, "Try a dark version");
      textarea.dispatchEvent(new Event("input", { bubbles: true }));
    });
    const send = host.querySelector<HTMLButtonElement>(
      'button[aria-label="Send"]',
    );
    await act(async () => send?.click());
    await waitFor(() => posts.length > 0);
    expect(posts[0]).toEqual({
      url: "/api/spaces/design/files/f1/messages",
      body: {
        message: "Try a dark version",
        page: "Landing",
        frame: "Landing/Hero A.svg",
      },
    });
  } finally {
    await act(async () => root.unmount());
    host.remove();
    globalThis.fetch = originalFetch;
    URL.createObjectURL = originalCreate;
  }
});
