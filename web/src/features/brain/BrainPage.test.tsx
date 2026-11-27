import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";
import type { BrainChange, DerivedRecord } from "./api";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter, Route, Routes, useLocation } =
  await import("react-router-dom");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { BrainPage } = await import("./BrainPage");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

const record: DerivedRecord = {
  id: "rec-bun",
  scope: "global",
  kind: "memory",
  subject: "user",
  attribute: "tooling",
  claimScope: "install",
  polarity: "positive",
  conditions: "",
  tier: "long_term",
  text: "The web app uses bun, not npm.",
  qualifiers: [],
  evidence: ["obs-1", "obs-2"],
  status: "active",
  version: 2,
  createdAt: "2026-11-12T08:00:00Z",
  updatedAt: "2026-11-13T08:00:00Z",
};

const mainRecord: DerivedRecord = {
  ...record,
  id: "rec-lint",
  text: "Run lint before submitting.",
};

const retiredRecord: DerivedRecord = {
  ...record,
  id: "rec-old",
  text: "Use the old build command.",
  status: "retired",
};

const changes: BrainChange[] = [
  {
    id: "chg-edit",
    at: "2026-11-13T08:00:00Z",
    actor: "dreamer",
    kind: "memory",
    action: "edited",
    operation: "rephrase",
    text: "The web app uses bun, not npm.",
    previousText: "Use bun.",
    recordId: "rec-bun",
    dreamId: "dream-1",
    undoable: true,
  },
  {
    id: "chg-stale",
    at: "2026-11-12T08:00:00Z",
    actor: "dreamer",
    kind: "memory",
    action: "added",
    operation: "add",
    text: "Use bun.",
    recordId: "rec-bun",
    dreamId: "dream-1",
    undoable: true,
  },
  {
    id: "pin-1",
    at: "2026-11-11T08:00:00Z",
    actor: "main",
    kind: "pin",
    action: "added",
    operation: "pin_add",
    text: "Target dev.",
    pinId: "pin-1",
    undoable: false,
  },
  {
    id: "chg-main",
    at: "2026-11-10T08:00:00Z",
    actor: "main",
    kind: "memory",
    action: "added",
    operation: "add",
    text: mainRecord.text,
    recordId: mainRecord.id,
    undoable: false,
  },
];

function Where() {
  return <span data-testid="where">{useLocation().pathname}</span>;
}

async function mount(path: string) {
  const calls: { url: string; method: string; body?: string }[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    calls.push({
      url,
      method,
      body: typeof init?.body === "string" ? init.body : undefined,
    });
    if (url === "/api/dreams/records")
      return Response.json({ records: [record, mainRecord, retiredRecord] });
    if (url.startsWith("/api/brain/changes")) return Response.json({ changes });
    if (url === "/api/pinned-instructions")
      return Response.json({ pins: [], budgetChars: 600 });
    if (url === "/api/skills") return Response.json({ items: [] });
    if (url === "/api/system/soul-memory")
      return Response.json({
        dataDir: "/tmp",
        memory: {
          name: "MEMORY.md",
          path: "/tmp/MEMORY.md",
          exists: true,
          updatedAt: null,
          sizeBytes: 5,
          lineCount: 1,
          content: "# Me",
        },
        soul: null,
        bootstrap: null,
        identityFiles: [],
        dailyFiles: [],
      });
    if (url === "/api/dreams/journal/chg-edit/undo" && method === "POST")
      return Response.json({ id: "chg-edit", status: "applied" });
    if (url === "/api/dreams/journal/chg-stale/undo" && method === "POST")
      return Response.json(
        {
          error:
            "record rec-bun changed since this change; undo would overwrite it",
        },
        { status: 409 },
      );
    return Response.json(
      { error: `unexpected ${method} ${url}` },
      { status: 404 },
    );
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
        <MemoryRouter initialEntries={[path]}>
          <Routes>
            <Route path="/brain/:tab" element={<BrainPage />} />
          </Routes>
          <Where />
        </MemoryRouter>
      </QueryClientProvider>,
    );
  });
  const settle = async () => {
    for (let i = 0; i < 5; i += 1)
      await act(async () => {
        await new Promise((resolve) => setTimeout(resolve, 0));
      });
  };
  await settle();
  return {
    container,
    calls,
    settle,
    unmount: () => act(() => root.unmount()),
  };
}

const click = (element: Element | null | undefined) =>
  act(async () => {
    (element as HTMLElement).click();
  });

const buttonNamed = (name: string) =>
  [...document.querySelectorAll("button, [role=menuitem]")].find(
    (element) =>
      element.getAttribute("aria-label") === name ||
      element.textContent?.trim() === name,
  );

test("redirects an unknown tab to Memory", async () => {
  const page = await mount("/brain/nope");
  expect(page.container.querySelector("[data-testid=where]")?.textContent).toBe(
    "/brain/memory",
  );
  await page.unmount();
});

test("Memory is read-only: records, recent changes, inspector and undo", async () => {
  const page = await mount("/brain/memory");
  const text = () => document.body.textContent ?? "";

  expect(text()).toContain("The web app uses bun, not npm.");
  expect(text()).toContain("Recent changes");
  expect(text()).toContain("Edited");
  expect(text()).toContain("2 observations");
  expect(text()).toContain("MEMORY.md");
  for (const label of ["Save", "Approve", "Reject", "Pin rule", "New skill"])
    expect(buttonNamed(label)).toBeUndefined();
  // A pin Main created is not undoable.
  expect(buttonNamed("Undo: Target dev.")).toBeUndefined();

  // The inspector shows provenance from the changelog.
  await click(page.container.querySelector(".brain-row[data-kind=memory]"));
  await page.settle();
  expect(text()).toContain("Backed by 2 observations");
  expect(text()).toContain("Long-term");

  // Undo with a reason posts it.
  await click(buttonNamed("Undo: The web app uses bun, not npm."));
  await page.settle();
  await click(buttonNamed("Undo: it is unclear"));
  await page.settle();
  const undo = page.calls.find((call) => call.url.endsWith("chg-edit/undo"));
  expect(undo?.method).toBe("POST");
  expect(JSON.parse(undo?.body ?? "{}")).toEqual({ reason: "unclear" });

  // A conflict shows inline on its row.
  await click(buttonNamed("Undo: Use bun."));
  await page.settle();
  await click(buttonNamed("Undo: it is wrong"));
  await page.settle();
  const row = [...document.querySelectorAll(".brain-feed-row")].find((item) =>
    item.textContent?.includes("Added"),
  );
  expect(row?.textContent).toContain(
    "Can't undo this: record rec-bun changed since this change",
  );
  await page.unmount();
});

test("Memory filters records and changes by learner and reveals retired records on demand", async () => {
  const page = await mount("/brain/memory");
  const list = () => page.container.querySelector(".brain-list")?.textContent;
  const feed = () => page.container.querySelector(".brain-feed")?.textContent;
  const main = page.container.querySelector(
    '[role="group"][aria-label="Learned by"] button[aria-label="Main"]',
  );
  const retired = buttonNamed("Retired");

  expect(list()).toContain(record.text);
  expect(list()).toContain(mainRecord.text);
  expect(list()).toContain("MEMORY.md");
  expect(list()).not.toContain(retiredRecord.text);

  await click(buttonNamed("View all"));
  expect(buttonNamed("Show fewer")).toBeDefined();
  expect(feed()).toContain(mainRecord.text);
  await click(buttonNamed("Show fewer"));

  await click(main);
  expect(main?.getAttribute("aria-pressed")).toBe("true");
  expect(list()).toContain(mainRecord.text);
  expect(list()).not.toContain(record.text);
  expect(list()).not.toContain("MEMORY.md");
  expect(feed()).toContain(mainRecord.text);
  expect(feed()).not.toContain(record.text);
  expect(buttonNamed("View all")).toBeUndefined();

  await click(main);
  expect(main?.getAttribute("aria-pressed")).toBe("false");
  expect(list()).toContain(record.text);
  expect(list()).toContain("MEMORY.md");

  await click(retired);
  expect(retired?.getAttribute("aria-pressed")).toBe("true");
  expect(list()).toContain(retiredRecord.text);
  expect(list()).not.toContain(record.text);

  await click(retired);
  expect(retired?.getAttribute("aria-pressed")).toBe("false");
  expect(list()).toContain(record.text);
  expect(list()).not.toContain(retiredRecord.text);
  await page.unmount();
});
