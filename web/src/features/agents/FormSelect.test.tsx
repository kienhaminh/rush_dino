import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register({ url: "http://127.0.0.1:5193" });

const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { FormSelect } = await import("./FormSelect");
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

afterAll(() => {
  GlobalRegistrator.unregister();
});

test("a FormSelect puts its value, empty included, into the form data like a native select", async () => {
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  await act(async () => {
    root.render(
      <form>
        <label htmlFor="tier">Model tier</label>
        <FormSelect
          id="tier"
          name="modelTier"
          defaultValue="deep"
          options={[
            { value: "", label: "Default" },
            { value: "deep", label: "Deep" },
          ]}
        />
        <FormSelect
          id="effort"
          name="effort"
          defaultValue=""
          options={[
            { value: "", label: "Default" },
            { value: "high", label: "High" },
          ]}
        />
      </form>,
    );
  });
  const data = new FormData(host.querySelector("form")!);
  expect(data.get("modelTier")).toBe("deep");
  expect(data.get("effort")).toBe("");
  const trigger = host.querySelector("#tier");
  expect(trigger?.textContent).toContain("Deep");
  expect(host.querySelector("#effort")?.textContent).toContain("Default");
  await act(async () => root.unmount());
  host.remove();
});
