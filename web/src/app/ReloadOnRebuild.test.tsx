import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter, useNavigate } = await import("react-router-dom");
const { ReloadOnRebuild } = await import("./ReloadOnRebuild");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

test("checks for a rebuild on in-app navigation and on a missing chunk", async () => {
  let checks = 0;
  const check = () => void checks++;
  let navigate: (to: string) => void = () => {};
  function Navigator() {
    navigate = useNavigate();
    return null;
  }

  const root = createRoot(
    document.body.appendChild(document.createElement("div")),
  );
  await act(async () =>
    root.render(
      <MemoryRouter initialEntries={["/chat"]}>
        <ReloadOnRebuild check={check} />
        <Navigator />
      </MemoryRouter>,
    ),
  );
  expect(checks).toBe(1);

  await act(async () => navigate("/agents"));
  expect(checks).toBe(2);

  await act(async () => {
    window.dispatchEvent(new Event("vite:preloadError"));
  });
  expect(checks).toBe(3);

  await act(async () => root.unmount());
  window.dispatchEvent(new Event("vite:preloadError"));
  expect(checks).toBe(3);
});
