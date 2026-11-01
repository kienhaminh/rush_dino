import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter, Route, Routes, useLocation } =
  await import("react-router-dom");
const { AgentsTeamPage } = await import("./AgentsTeamPage");
const { PageActionsSlot } = await import("@/components/pageActionsSlot");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

function Where() {
  const location = useLocation();
  return <output id="where">{location.pathname + location.search}</output>;
}

async function render(url: string) {
  const actions = document.body.appendChild(document.createElement("div"));
  const host = document.body.appendChild(document.createElement("div"));
  await act(async () =>
    createRoot(host).render(
      <PageActionsSlot.Provider value={{ actions, controls: null }}>
        <MemoryRouter initialEntries={[url]}>
          <Routes>
            <Route
              path="/agents"
              element={
                <AgentsTeamPage
                  agents={<p id="view">agents</p>}
                  activity={<p id="view">activity</p>}
                />
              }
            />
          </Routes>
          <Where />
        </MemoryRouter>
      </PageActionsSlot.Provider>,
    ),
  );
  const buttons = () => [
    ...actions.querySelectorAll<HTMLElement>("button[aria-pressed]"),
  ];
  const view = () => host.querySelector("#view")?.textContent;
  const where = () => host.querySelector("#where")?.textContent;
  return { buttons, view, where };
}

test("Agents and Activity share one page, switched from the title bar", async () => {
  const { buttons, view, where } = await render("/agents");
  expect(buttons().map((r) => r.textContent)).toEqual(["Agents", "Activity"]);
  expect(buttons()[0]!.getAttribute("aria-pressed")).toBe("true");
  expect(view()).toBe("agents");
  await act(async () => buttons()[1]!.click());
  expect(view()).toBe("activity");
  expect(where()).toBe("/agents?view=activity");
  await act(async () => buttons()[0]!.click());
  expect(where()).toBe("/agents");
});

test("the activity view opens from its URL", async () => {
  const { buttons, view } = await render("/agents?view=activity");
  expect(view()).toBe("activity");
  expect(buttons()[1]!.getAttribute("aria-pressed")).toBe("true");
});
