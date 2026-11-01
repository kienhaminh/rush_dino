import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { QueryClient, QueryClientProvider } =
  await import("@tanstack/react-query");
const { MemoryRouter, Route, Routes } = await import("react-router-dom");
const { ProjectsIndex } = await import("./ProjectsIndex");
const { projectKeys } = await import("./api");

(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

async function render(items: { id: string; name: string }[]) {
  const client = new QueryClient();
  client.setQueryData(projectKeys.all, { items });
  const host = document.body.appendChild(document.createElement("div"));
  await act(async () =>
    createRoot(host).render(
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/projects"]}>
          <Routes>
            <Route path="/projects" element={<ProjectsIndex />} />
            <Route path="/projects/:id" element={<p>opened</p>} />
          </Routes>
        </MemoryRouter>
      </QueryClientProvider>,
    ),
  );
  return host;
}

test("Projects opens the first project", async () => {
  const host = await render([
    { id: "a", name: "Alpha" },
    { id: "b", name: "Beta" },
  ]);
  expect(host.textContent).toBe("opened");
});

test("with no projects it says where to make one", async () => {
  const host = await render([]);
  expect(host.textContent).toContain("No projects yet");
});
