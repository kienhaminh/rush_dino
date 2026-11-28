import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter } = await import("react-router-dom");
const { MarkdownContent, MarkdownLinkProvider } =
  await import("./MarkdownContent");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

async function render(content: string) {
  const host = document.body.appendChild(document.createElement("div"));
  const view = createRoot(host);
  await act(async () =>
    view.render(
      <MemoryRouter>
        <MarkdownContent content={content} />
      </MemoryRouter>,
    ),
  );
  return {
    host,
    unmount: () => act(async () => view.unmount()),
  };
}

const texts = (host: Element, selector: string) =>
  [...host.querySelectorAll(selector)].map((node) => node.textContent);

test("renders headings, emphasis and nested lists as GFM", async () => {
  const { host, unmount } = await render(
    "## Plan\n\nIt is *quick* and ~~slow~~.\n\n- one\n  - nested\n\n> Quoted",
  );
  expect(host.querySelector("h2.md-heading")?.textContent).toBe("Plan");
  expect(host.querySelector("em")?.textContent).toBe("quick");
  expect(host.querySelector("del")?.textContent).toBe("slow");
  expect(host.querySelectorAll("ul.md-list ul.md-list li")).toHaveLength(1);
  expect(host.querySelector("blockquote")?.textContent?.trim()).toBe("Quoted");
  await unmount();
});

test("keeps a numbered list's numbers, with each item's explanation inside it", async () => {
  const { host, unmount } = await render(
    "1. Read\nWhy it matters.\n2. Report\n\nThen:\n\n4. Later",
  );
  const lists = [...host.querySelectorAll("ol.md-list")];
  expect(lists.map((list) => list.getAttribute("start"))).toEqual([null, "4"]);
  expect(texts(lists[0]!, ":scope > li")).toEqual([
    "Read\nWhy it matters.",
    "Report",
  ]);
  await unmount();
});

test("reads a table right after a paragraph, with alignment", async () => {
  const { host, unmount } = await render(
    "Cleanup:\n| Target | Size |\n|---|---:|\n| `~/.npm` | 796 MB |",
  );
  expect(host.querySelector("p")?.textContent).toBe("Cleanup:");
  expect(texts(host, "table th")).toEqual(["Target", "Size"]);
  expect(texts(host, "table td")).toEqual(["~/.npm", "796 MB"]);
  expect((host.querySelectorAll("td")[1] as HTMLElement).style.textAlign).toBe(
    "right",
  );
  await unmount();
});

test("reads a table right under a list item", async () => {
  const { host, unmount } = await render(
    "- Risk by crate\n| Crate | Risk |\n|---|---|\n| agent | High |\n- Next",
  );
  expect(texts(host, "li")).toEqual(["Risk by crate", "Next"]);
  expect(texts(host, "th")).toEqual(["Crate", "Risk"]);
  expect(texts(host, "td")).toEqual(["agent", "High"]);
  await unmount();
});

test("ends a table at its last row when text follows without a blank line", async () => {
  const { host, unmount } = await render(
    "| Option | Plan |\n|---|---|\n| A | Demo |\nOne thing to note.",
  );
  expect(texts(host, "td")).toEqual(["A", "Demo"]);
  expect(texts(host, "p")).toEqual(["One thing to note."]);
  await unmount();
});

test("splits a title the model ran into a pipe-led table's header", async () => {
  const { host, unmount } = await render(
    "Overview| Agent | Result |\n|---|---|\n| Rex | Done |",
  );
  expect(host.querySelector("p")?.textContent).toBe("Overview");
  expect(texts(host, "th")).toEqual(["Agent", "Result"]);
  await unmount();
});

test("keeps unsafe and app-scheme links as text", async () => {
  const { host, unmount } = await render(
    "[Site](rushdino://app/x) [Docs](https://bun.sh/docs) " +
      "[Bad](javascript:alert(1)) and https://a.dev/x.",
  );
  const links = [...host.querySelectorAll("a.md-link")];
  expect(links.map((link) => link.getAttribute("href"))).toEqual([
    "https://bun.sh/docs",
    "https://a.dev/x",
  ]);
  expect(links[0]!.getAttribute("target")).toBe("_blank");
  expect(host.textContent).toContain("Site");
  expect(host.textContent).toContain("Bad");
  await unmount();
});

test("renders a fenced block with its language and copy button, and no images", async () => {
  const { host, unmount } = await render(
    '```toml\nname = "x"\n```\n\n![Chart](https://example.com/c.png) `inline`',
  );
  expect(host.querySelector(".md-code-lang")?.textContent).toBe("toml");
  expect(host.querySelector(".md-code-block code")?.textContent).toBe(
    'name = "x"',
  );
  expect(host.querySelector('button[aria-label="Copy code"]')).not.toBeNull();
  expect(host.querySelector("img")).toBeNull();
  expect(host.querySelector(".md-image-alt")?.textContent).toBe("Chart");
  expect(host.querySelector("code.md-inline-code")?.textContent).toBe("inline");
  await unmount();
});

test("a screen's link handler takes over the in-app links it handles", async () => {
  const handled: string[] = [];
  const host = document.body.appendChild(document.createElement("div"));
  const view = createRoot(host);
  await act(async () =>
    view.render(
      <MemoryRouter>
        <MarkdownLinkProvider
          value={(href) => {
            handled.push(href);
            return href.startsWith("/spaces/office/");
          }}
        >
          <MarkdownContent content="[Report](/spaces/office/p1) [Board](/board) [Web](https://example.com)" />
        </MarkdownLinkProvider>
      </MemoryRouter>,
    ),
  );
  const click = (text: string, shiftKey = false) => {
    const link = [...host.querySelectorAll("a")].find(
      (a) => a.textContent === text,
    )!;
    const event = new MouseEvent("click", {
      bubbles: true,
      cancelable: true,
      shiftKey,
    });
    link.dispatchEvent(event);
    return event.defaultPrevented;
  };
  // A shift-click keeps its browser meaning.
  expect(click("Report", true)).toBe(false);
  expect(click("Report")).toBe(true);
  expect(click("Board")).toBe(false);
  click("Web");
  // External links never reach the handler.
  expect(handled).toEqual(["/spaces/office/p1", "/board"]);
  await act(async () => view.unmount());
  host.remove();
});
