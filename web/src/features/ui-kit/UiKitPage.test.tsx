import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter } = await import("react-router-dom");
const { UiKitPage } = await import("./UiKitPage");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

test("lists every component group with a jump link and live samples", async () => {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  await act(async () =>
    root.render(
      <MemoryRouter initialEntries={["/ui-kit"]}>
        <UiKitPage />
      </MemoryRouter>,
    ),
  );

  const headings = [...host.querySelectorAll(".ui-kit-section-title")].map(
    (h) => h.textContent,
  );
  expect(headings).toEqual([
    "Colors",
    "Typography",
    "Icons",
    "Buttons",
    "Icon buttons",
    "Menu bar",
    "Menus and overlays",
    "Tabs and toggles",
    "Forms",
    "Badges and status",
    "Cards",
    "Charts",
    "Workflows",
    "Agent traces",
    "Tables",
    "Skeletons",
    "Feedback",
    "Chat",
    "Intelligent UI",
  ]);
  const links = [
    ...host.querySelectorAll("nav[aria-label='UI kit sections'] a"),
  ];
  expect(links).toHaveLength(headings.length);
  for (const link of links) {
    expect(
      host.querySelector(link.getAttribute("href")!)?.tagName.toLowerCase(),
    ).toBe("section");
    // The app uses a HashRouter: a default anchor jump would change the route.
    expect(
      link.dispatchEvent(
        new MouseEvent("click", { bubbles: true, cancelable: true }),
      ),
    ).toBe(false);
  }

  expect(host.querySelector("[role='menubar']")).not.toBeNull();
  expect(
    host.querySelectorAll("#ui-kit-icons [data-icon-name]").length,
  ).toBeGreaterThan(20);
  for (const label of [
    "Sample token usage by day",
    "Sample latency by day",
    "Sample cache hit rate range",
  ]) {
    expect(
      host.querySelector(`#ui-kit-charts [aria-label="${label}"]`),
    ).not.toBeNull();
  }
  expect(
    host.querySelectorAll("#ui-kit-workflows .workflow-node"),
  ).toHaveLength(5);
  expect(
    host.querySelectorAll("#ui-kit-workflows .workflow-status-icon").length,
  ).toBeGreaterThanOrEqual(10);
  expect(
    host.querySelectorAll("#ui-kit-skeletons [data-slot='skeleton']").length,
  ).toBeGreaterThan(20);
  expect(
    host.querySelector("#ui-kit-skeletons [role='status']"),
  ).not.toBeNull();
  expect(host.querySelectorAll("#ui-kit-traces .trace-span-row")).toHaveLength(
    7,
  );
  expect(
    host.querySelector("#ui-kit-traces .trace-root-cause")?.textContent,
  ).toBe("root cause");
  expect(
    host.querySelectorAll("#ui-kit-traces .trace-history-row"),
  ).toHaveLength(3);
  expect(
    host.querySelector("#ui-kit-chat [aria-label='RushDino is working']"),
  ).not.toBeNull();
  expect(host.querySelector("#ui-kit-chat .chat-question")).not.toBeNull();
  expect(
    host.querySelector("#ui-kit-chat .thinking-trace .thinking-header")
      ?.textContent,
  ).toContain("Worked for 8s");
  // A finished trace folds its steps; the header opens them again.
  expect(host.querySelector("#ui-kit-chat .thinking-fold.open")).toBeNull();
  await act(async () =>
    host
      .querySelector<HTMLButtonElement>(
        "#ui-kit-chat .thinking-trace .thinking-header",
      )!
      .click(),
  );
  expect(host.querySelector("#ui-kit-chat .thinking-fold.open")).not.toBeNull();
  expect(host.querySelectorAll("#ui-kit-chat .thinking-step")).toHaveLength(5);
  expect(host.querySelector("#ui-kit-chat .thinking-step.done")).toBeNull();
  expect(host.querySelectorAll("#ui-kit-chat .answer-source")).toHaveLength(5);
  expect(host.querySelectorAll("#ui-kit-chat .answer-cite")).toHaveLength(4);
  expect(host.querySelector("#ui-kit-chat .answer-cursor")).toBeNull();
  expect(
    host.querySelector("#ui-kit-chat .thinking-source.more")?.textContent,
  ).toBe("+1 more");
  expect(
    host.querySelectorAll(
      "#ui-kit-intelligent-ui [aria-label='Interactive panel']",
    ),
  ).toHaveLength(3);
  for (const button of host.querySelectorAll("#ui-kit-icon-buttons button"))
    expect(button.getAttribute("aria-label")).toBeTruthy();

  await act(async () => root.unmount());
});
