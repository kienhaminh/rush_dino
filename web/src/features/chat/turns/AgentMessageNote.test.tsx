import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { MemoryRouter } = await import("react-router-dom");
const { AgentMessageNote } = await import("./AgentMessageNote");
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

type Agents = Parameters<typeof AgentMessageNote>[0]["agents"];
const agent = (id: string, name: string, teamRole?: string) =>
  [
    id,
    { id, name, teamRole, description: "", emoji: "", workspace: "" },
  ] as const;
const agents = new Map([
  agent("tri", "Triceratops", "Review"),
  agent("ank", "Ankylo", "Dev"),
  agent("par", "Parasaur"),
  agent("ste", "Stego"),
  agent("bro", "Bronto"),
]) as unknown as Agents;

async function render(targetAgentIds: string[]) {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  await act(async () =>
    root.render(
      <MemoryRouter>
        <AgentMessageNote
          targetAgentIds={targetAgentIds}
          agents={agents}
        />
      </MemoryRouter>,
    ),
  );
  return { host, unmount: () => act(async () => root.unmount()) };
}

test("each messaged bot is a chip that opens its conversation, with its role and without inline time", async () => {
  const { host, unmount } = await render(["tri", "ank"]);
  const links = [...host.querySelectorAll("a")];
  expect(links.map((a) => a.textContent)).toEqual([
    "Triceratops · Review",
    "Ankylo · Dev",
  ]);
  expect(links.map((a) => a.getAttribute("href"))).toEqual([
    "/chat/tri",
    "/chat/ank",
  ]);
  expect(host.textContent).toContain("Messaged");
  expect(host.textContent).not.toContain("9:41");
  await unmount();
});

test("three bots compact into an avatar-only stack", async () => {
  const { host, unmount } = await render(["tri", "ank", "par"]);
  const links = [...host.querySelectorAll("a")];
  expect(links).toHaveLength(3);
  expect(links.every((a) => a.textContent === "")).toBe(true);
  expect(links.map((a) => a.getAttribute("aria-label"))).toEqual([
    "Triceratops · Review",
    "Ankylo · Dev",
    "Parasaur",
  ]);
  expect(links.map((a) => a.getAttribute("href"))).toEqual([
    "/chat/tri",
    "/chat/ank",
    "/chat/par",
  ]);
  expect(host.textContent).not.toContain("Triceratops");
  expect(host.textContent).not.toContain(",");
  expect(host.textContent).not.toContain("and");
  await unmount();
});

test("past three bots stay avatar-only and fold the rest into +N", async () => {
  const { host, unmount } = await render(["tri", "ank", "par", "ste", "bro"]);
  const links = [...host.querySelectorAll("a")];
  expect(links).toHaveLength(3);
  expect(links.every((a) => a.textContent === "")).toBe(true);
  expect(host.textContent).toContain("+2");
  expect(host.textContent).not.toContain("Triceratops");
  await unmount();
});

test("renders no message detail toggle button or expandable panel", async () => {
  const { host, unmount } = await render(["tri", "ank", "par", "ste"]);
  expect(host.querySelector('button[aria-label="Show messages"]')).toBeNull();
  expect(host.querySelector('button[aria-label="Hide messages"]')).toBeNull();
  expect(host.querySelector("button")).toBeNull();
  expect(host.textContent).toContain("+1");
  await unmount();
});
