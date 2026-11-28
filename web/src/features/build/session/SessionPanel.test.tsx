import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, beforeEach, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());
beforeEach(() => window.localStorage.clear());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter } = await import("react-router-dom");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { SessionPanel } = await import("./SessionPanel");
const { openPage, useSessionPanelState } =
  await import("./useSessionPanelState");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const ESC = "\u001b";
// The first bytes of a PNG, enough for the viewer to show it.
const PNG = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

async function waitFor(check: () => boolean) {
  for (let i = 0; i < 80 && !check(); i++) {
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 25));
    });
  }
}

type Call = { url: string; method: string };

/** A fake server for one session's panel: git, files, an image, processes and Office pages. */
function fakeServer(calls: Call[]) {
  let devState: "running" | "killed" = "running";
  return (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    calls.push({ url, method });
    const base = "/api/spaces/build/sessions/sess-1";
    if (url === `${base}/git`)
      return Response.json({
        changes: {
          state: "ready",
          totalFiles: 1,
          files: [{ path: "src/app.ts", added: 2, deleted: 1 }],
        },
        pullRequest: { state: "none" },
      });
    if (url === `${base}/diff?path=src%2Fapp.ts`)
      return Response.json({
        path: "src/app.ts",
        patch: "@@ -1 +1 @@\n-old line\n+new line\n",
        truncated: false,
      });
    if (url === `${base}/tree`)
      return Response.json({
        files: ["README.md", "docs/shot.png", "src/app.ts"],
        truncated: false,
        source: "git",
      });
    if (url === `${base}/file?path=README.md`)
      return Response.json({
        path: "README.md",
        size: 40,
        binary: false,
        truncated: false,
        content: "# Readme\n\n![Shot](docs/shot.png)\n",
      });
    if (url === `${base}/file?path=docs%2Fshot.png`)
      return Response.json({
        path: "docs/shot.png",
        size: 2048,
        binary: true,
        truncated: false,
        content: null,
      });
    if (url === `${base}/raw?path=docs%2Fshot.png`)
      return new Response(PNG, { headers: { "content-type": "image/png" } });
    if (url === `${base}/processes`)
      return Response.json({
        items: [
          {
            id: "proc-1",
            name: "dev",
            command: "bun run dev",
            cwd: "/tmp/p",
            state: devState,
            startedAt: "2026-11-28T10:00:00Z",
            owner: { actor: "build-engineer" },
          },
        ],
      });
    if (url.startsWith("/api/background-processes/proc-1/logs"))
      return Response.json({
        process: { id: "proc-1" },
        lines: url.includes("tail=")
          ? [
              { seq: 0, stream: "stdout", text: `${ESC}[32mready${ESC}[0m` },
              { seq: 1, stream: "stderr", text: `${ESC}[1;31mwarn` },
            ]
          : [],
        next: 2,
        dropped: 0,
        truncated: false,
      });
    if (url === "/api/background-processes/proc-1/stop" && method === "POST") {
      devState = "killed";
      return Response.json({ id: "proc-1", state: "killed" });
    }
    if (url === "/api/spaces/office/pages/page-1")
      return Response.json({
        id: "page-1",
        parentId: null,
        section: "team",
        title: "Release notes",
        trashed: false,
        createdBy: "main",
        createdAt: "2026-11-28T10:00:00Z",
        updatedAt: "2026-11-28T10:00:00Z",
        properties: {},
        blocks: [],
        conversationId: null,
      });
    if (url === "/api/spaces/office/pages/gone")
      return Response.json({ error: "not found" }, { status: 404 });
    return Response.json({ items: [] });
  }) as typeof fetch;
}

function Harness({ sessionId }: { sessionId: string }) {
  const [state, update] = useSessionPanelState(sessionId);
  return (
    <>
      <button
        type="button"
        onClick={() => update((s) => openPage(s, "page-1"))}
      >
        open page
      </button>
      <button type="button" onClick={() => update((s) => openPage(s, "gone"))}>
        open gone
      </button>
      <SessionPanel
        sessionId={sessionId}
        overview={<p>Inspector here</p>}
        state={state}
        update={update}
        onClose={() => {}}
      />
    </>
  );
}

async function mount(sessionId = "sess-1") {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const render = async (id: string) =>
    act(async () =>
      root.render(
        <QueryClientProvider client={client}>
          <MemoryRouter>
            <Harness key={id} sessionId={id} />
          </MemoryRouter>
        </QueryClientProvider>,
      ),
    );
  await render(sessionId);
  const tab = (name: string) =>
    Array.from(host.querySelectorAll<HTMLElement>('[role="tab"]')).find((el) =>
      el.textContent?.startsWith(name),
    );
  const button = (label: string) =>
    Array.from(host.querySelectorAll<HTMLButtonElement>("button")).find(
      (el) =>
        el.getAttribute("aria-label") === label ||
        el.textContent?.trim() === label,
    );
  const unmount = async () => {
    await act(async () => root.unmount());
    host.remove();
  };
  return { host, tab, button, render, unmount };
}

test("the Changes tab counts the changed files and shows the opened file's diff", async () => {
  const originalFetch = globalThis.fetch;
  globalThis.fetch = fakeServer([]);
  const { host, tab, unmount } = await mount();
  try {
    await waitFor(() => tab("Changes")?.textContent === "Changes1");
    expect(host.textContent).toContain("Inspector here");
    await act(async () => tab("Changes")!.click());
    await waitFor(() => Boolean(host.textContent?.includes("new line")));
    expect(host.textContent).toContain("old line");
    expect(
      host.querySelector('ul[aria-label="Changed files"]')?.textContent,
    ).toContain("src/app.ts+2−1");
  } finally {
    await unmount();
    globalThis.fetch = originalFetch;
  }
});

test("the Files tab shows an image on a checkerboard and a Markdown file's project image", async () => {
  const originalFetch = globalThis.fetch;
  globalThis.fetch = fakeServer([]);
  const { host, tab, button, unmount } = await mount();
  try {
    await act(async () => tab("Files")!.click());
    await waitFor(() => Boolean(host.textContent?.includes("README.md")));
    await act(async () => button("docs")!.click());
    await act(async () => button("shot.png")!.click());
    await waitFor(() => Boolean(host.querySelector("img")));
    const image = host.querySelector("img")!;
    // A data URL, since the page's CSP allows data: images and not blob: ones.
    expect(image.getAttribute("src")).toStartWith("data:image/png");
    expect(host.querySelector(".image-checkerboard")).not.toBeNull();
    expect(host.textContent).toContain("2 KB");

    await act(async () => button("Pick a file")!.click());
    await act(async () => button("README.md")!.click());
    await waitFor(() => Boolean(host.querySelector('img[alt="Shot"]')));
    expect(
      host.querySelector('img[alt="Shot"]')?.getAttribute("src"),
    ).toStartWith("data:image/png");
    expect(host.querySelector("h1")?.textContent).toBe("Readme");
  } finally {
    await unmount();
    globalThis.fetch = originalFetch;
  }
});

test("the Processes tab draws ANSI colours and stops a running process", async () => {
  const originalFetch = globalThis.fetch;
  const calls: Call[] = [];
  globalThis.fetch = fakeServer(calls);
  const { host, tab, button, unmount } = await mount();
  try {
    await waitFor(() => Boolean(tab("Processes")?.textContent?.endsWith("1")));
    await act(async () => tab("Processes")!.click());
    await waitFor(() => Boolean(host.querySelector('[role="log"] .ansi-run')));
    const runs = Array.from(
      host.querySelectorAll<HTMLElement>('[role="log"] .ansi-run'),
    );
    expect(runs[0]?.textContent).toBe("ready");
    expect(runs[0]?.style.getPropertyValue("--ansi-fg")).toBe("var(--success)");
    expect(runs[1]?.textContent).toBe("warn");
    expect(runs[1]?.className).toContain("font-semibold");
    expect(host.querySelector('[role="log"]')?.textContent).not.toContain(ESC);

    await act(async () => button("Stop")!.click());
    await waitFor(() => !button("Stop"));
    expect(
      calls.some(
        (call) =>
          call.url === "/api/background-processes/proc-1/stop" &&
          call.method === "POST",
      ),
    ).toBe(true);
  } finally {
    await unmount();
    globalThis.fetch = originalFetch;
  }
});

test("Office pages open as tabs after the fixed four, close, and a missing one drops", async () => {
  const originalFetch = globalThis.fetch;
  globalThis.fetch = fakeServer([]);
  const { host, tab, button, unmount } = await mount();
  try {
    await act(async () => button("open page")!.click());
    await waitFor(() => Boolean(tab("Release notes")));
    expect(
      Array.from(host.querySelectorAll('[role="tab"]')).map((el) =>
        el.textContent?.replace(/\d+$/, ""),
      ),
    ).toEqual(["Overview", "Changes", "Files", "Processes", "Release notes"]);
    expect(tab("Release notes")?.getAttribute("aria-selected")).toBe("true");

    await act(async () => button("open gone")!.click());
    await waitFor(() => !tab("Untitled page"));
    expect(tab("Untitled page")).toBeUndefined();

    // Closing the active page tab activates the tab on its left.
    await act(async () => tab("Release notes")!.click());
    await act(async () => button("Close Release notes")!.click());
    expect(tab("Release notes")).toBeUndefined();
    expect(tab("Processes")?.getAttribute("aria-selected")).toBe("true");
  } finally {
    await unmount();
    globalThis.fetch = originalFetch;
  }
});

test("each session keeps its own panel in this browser", async () => {
  const originalFetch = globalThis.fetch;
  globalThis.fetch = fakeServer([]);
  const { tab, render, unmount } = await mount();
  try {
    await act(async () => tab("Files")!.click());
    await render("sess-2");
    expect(tab("Overview")?.getAttribute("aria-selected")).toBe("true");
    await render("sess-1");
    expect(tab("Files")?.getAttribute("aria-selected")).toBe("true");
  } finally {
    await unmount();
    globalThis.fetch = originalFetch;
  }
});
