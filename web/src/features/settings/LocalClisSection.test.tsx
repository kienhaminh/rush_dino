import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { LocalClisSection } = await import("./LocalClisSection");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

async function flushUi() {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 25));
  });
}

test("LocalClisSection renders Coding Agent CLIs header with Check again, brand icons, and refreshes", async () => {
  const originalFetch = globalThis.fetch;
  let calls = 0;
  let secondPass = false;

  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url === "/api/system/capabilities") {
      calls += 1;
      return new Response(
        JSON.stringify({
          generatedAt: "2026-11-26T00:00:00Z",
          activeProvider: "openai",
          effectiveProfileId: "prof-1",
          localClis: [
            {
              id: "codex",
              binary: "codex",
              available: true,
              path: "/opt/homebrew/bin/codex",
              capabilities: ["coding", "images", "dictation"],
              usageHint: "Run bounded coding tasks via `codex exec`",
              layer: "layer_b_cli_tool",
              authMode: "cli_only",
              boundary: "cli_only",
            },
            {
              id: "claude",
              binary: "claude",
              available: secondPass,
              path: secondPass ? "/opt/homebrew/bin/claude" : null,
              capabilities: ["coding"],
              usageHint: "Run bounded coding tasks via `claude -p`",
              layer: "layer_b_cli_tool",
              authMode: "cli_only",
              boundary: "cli_only",
            },
            {
              id: "agy",
              binary: "agy",
              available: true,
              path: "/Users/me/.local/bin/agy",
              capabilities: ["coding", "images"],
              usageHint: "Run Antigravity CLI workflows via `agy`",
              layer: "layer_b_cli_tool",
              authMode: "cli_only",
              boundary: "cli_only",
            },
            {
              id: "opencode",
              binary: "opencode",
              available: secondPass,
              path: secondPass ? "/Users/me/.opencode/bin/opencode" : null,
              capabilities: ["coding"],
              usageHint: "Run OpenCode CLI coding tasks via `opencode run`",
              layer: "layer_b_cli_tool",
              authMode: "cli_only",
              boundary: "cli_only",
            },
            {
              id: "git",
              binary: "git",
              available: true,
              path: "/usr/bin/git",
              capabilities: ["vcs", "diff", "history"],
              usageHint: "Inspect repository status via `git`",
              layer: "layer_b_cli_tool",
              authMode: "cli_only",
              boundary: "cli_only",
            },
          ],
        }),
        { status: 200 },
      );
    }
    return new Response(JSON.stringify({}), { status: 404 });
  }) as typeof fetch;

  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 } },
  });
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);

  try {
    await act(async () => {
      root.render(
        <QueryClientProvider client={client}>
          <LocalClisSection />
        </QueryClientProvider>,
      );
    });
    await flushUi();

    expect(calls).toBe(1);
    expect(host.textContent).toContain("Coding Agent CLIs");
    expect(host.textContent).toContain("Codex");
    expect(host.textContent).toContain("Claude Code");
    expect(host.textContent).toContain("Antigravity");
    expect(host.textContent).toContain("OpenCode");
    expect(host.textContent).toContain("Missing");
    expect(host.textContent).not.toContain("/usr/bin/git");
    expect(host.textContent).not.toContain("ready");

    const logoSrcs = Array.from(host.querySelectorAll("img")).map((img) =>
      img.getAttribute("src"),
    );
    expect(logoSrcs).toEqual([
      "/providers/openai.svg",
      "/providers/claude-color.svg",
      "/providers/antigravity.svg",
      "/providers/opencode.svg",
    ]);

    secondPass = true;
    const button = Array.from(host.querySelectorAll("button")).find((btn) =>
      btn.textContent?.includes("Check again"),
    );
    expect(button).toBeDefined();

    await act(async () => button!.click());
    await flushUi();

    expect(calls).toBe(2);
    expect(host.textContent).toContain("/opt/homebrew/bin/claude");
    expect(host.textContent).not.toContain("Missing");
  } finally {
    await act(async () => root.unmount());
    host.remove();
    globalThis.fetch = originalFetch;
  }
});
