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

test("without a title bar the actions stay in the page", async () => {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () =>
      root.render(
        <PageActions>
          <button>New agent</button>
        </PageActions>,
      ),
    );
    expect(host.textContent).toBe("New agent");
  } finally {
    await act(async () => root.unmount());
    host.remove();
  }
});

test("a page's own controls join the workspace controls", async () => {
  const actions = document.body.appendChild(document.createElement("div"));
  const controls = document.body.appendChild(document.createElement("div"));
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () =>
      root.render(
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
  } finally {
    await act(async () => root.unmount());
    host.remove();
    actions.remove();
    controls.remove();
  }
});

test("leading pieces follow the title, or join the actions without a slot", async () => {
  const leading = document.body.appendChild(document.createElement("div"));
  const actions = document.body.appendChild(document.createElement("div"));
  const controls = document.body.appendChild(document.createElement("div"));
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  try {
    await act(async () =>
      root.render(
        <PageActionsSlot.Provider value={{ leading, actions, controls }}>
          <PageActions at="leading">
            <button>Memory</button>
          </PageActions>
        </PageActionsSlot.Provider>,
      ),
    );
    expect(leading.textContent).toBe("Memory");
    await act(async () =>
      root.render(
        <PageActionsSlot.Provider value={{ actions, controls }}>
          <PageActions at="leading">
            <button>Memory</button>
          </PageActions>
        </PageActionsSlot.Provider>,
      ),
    );
    expect(actions.textContent).toBe("Memory");
  } finally {
    await act(async () => root.unmount());
    host.remove();
    leading.remove();
    actions.remove();
    controls.remove();
  }
});
