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
          items={[]}
          agents={agents}
          createdAt={new Date(2026, 10, 28, 9, 41).toISOString()}
        />
      </MemoryRouter>,
    ),
  );
  return { host, unmount: () => act(async () => root.unmount()) };
}

test("each messaged bot is a chip that opens its conversation, with its role and the time", async () => {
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
  expect(host.textContent).toContain("9:41");
  await unmount();
});

test("past three bots the rest fold into +N", async () => {
  const { host, unmount } = await render(["tri", "ank", "par", "ste", "bro"]);
  expect(host.querySelectorAll("a").length).toBe(3);
  expect(host.textContent).toContain("+2");
  await unmount();
});
