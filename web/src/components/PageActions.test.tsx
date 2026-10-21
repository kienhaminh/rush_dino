import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { PageActions } = await import("./PageActions");
const { PageActionsSlot } = await import("./pageActionsSlot");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

test("a page's actions render in the title bar slot", async () => {
  const slot = document.body.appendChild(document.createElement("div"));
  const host = document.body.appendChild(document.createElement("div"));
  await act(async () =>
    createRoot(host).render(
      <PageActionsSlot.Provider value={{ actions: slot, controls: null }}>
        <main>
          <PageActions>
            <button>New agent</button>
          </PageActions>
        </main>
      </PageActionsSlot.Provider>,
    ),
  );
  expect(slot.textContent).toBe("New agent");
  expect(host.textContent).toBe("");
});

test("without a title bar the actions stay in the page", async () => {
  const host = document.body.appendChild(document.createElement("div"));
  await act(async () =>
    createRoot(host).render(
      <PageActions>
        <button>New agent</button>
      </PageActions>,
    ),
  );
  expect(host.textContent).toBe("New agent");
});

test("a page's own controls join the workspace controls", async () => {
  const actions = document.body.appendChild(document.createElement("div"));
  const controls = document.body.appendChild(document.createElement("div"));
  const host = document.body.appendChild(document.createElement("div"));
  await act(async () =>
    createRoot(host).render(
      <PageActionsSlot.Provider value={{ actions, controls }}>
        <PageActions>
          <button>Board</button>
        </PageActions>
        <PageActions at="controls">
          <button>Runtime status</button>
        </PageActions>
      </PageActionsSlot.Provider>,
    ),
  );
  expect(actions.textContent).toBe("Board");
  expect(controls.textContent).toBe("Runtime status");
  expect(host.textContent).toBe("");
});
