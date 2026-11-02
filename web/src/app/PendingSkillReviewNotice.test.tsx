import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter } = await import("react-router-dom");
const { PendingSkillReviewNotice } = await import("./PendingSkillReviewNotice");
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;
afterAll(() => GlobalRegistrator.unregister());

test("groups new reviews after the initial list and ignores unchanged polls", async () => {
  const root = createRoot(
    document.body.appendChild(document.createElement("div")),
  );
  async function show(reviews?: { id: string }[]) {
    await act(async () =>
      root.render(
        <MemoryRouter>
          <PendingSkillReviewNotice reviews={reviews} />
        </MemoryRouter>,
      ),
    );
  }
  try {
    await show();
    await show([{ id: "existing" }]);
    expect(document.querySelector('[role="status"]')).toBeNull();

    await show([{ id: "existing" }, { id: "new-1" }, { id: "new-2" }]);
    expect(document.querySelector('[role="status"]')?.textContent).toContain(
      "2 new skill proposals are ready",
    );
    expect(
      document.querySelector<HTMLAnchorElement>('a[href="/learning"]')
        ?.textContent,
    ).toContain("View Learning");

    await show([{ id: "existing" }, { id: "new-2" }]);
    expect(document.querySelector('[role="status"]')?.textContent).toContain(
      "1 new skill proposal is ready",
    );
    const dismiss = document.querySelector<HTMLButtonElement>(
      'button[aria-label="Dismiss skill proposal notice"]',
    )!;
    await act(async () => dismiss.click());
    expect(document.querySelector('[role="status"]')).toBeNull();
    await show([{ id: "existing" }, { id: "new-2" }]);
    expect(document.querySelector('[role="status"]')).toBeNull();
    await show([{ id: "existing" }, { id: "new-2" }, { id: "new-3" }]);
    expect(document.querySelector('[role="status"]')?.textContent).toContain(
      "1 new skill proposal is ready",
    );
  } finally {
    await act(async () => root.unmount());
    document.body.innerHTML = "";
  }
});
