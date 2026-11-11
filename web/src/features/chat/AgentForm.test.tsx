import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());
const { act } = await import("react");
const { createRoot } = await import("react-dom/client");
const { AgentForm } = await import("./AgentForm");
import type { FormSpec } from "./api";
(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true;

test("ordinary text fields with defaults do not require omitted choice metadata", async () => {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  const spec = JSON.parse(
    '{"kind":"form","title":"Details","fields":[{"name":"text","label":"Text","type":"text","defaultValue":"Keep this"}]}',
  ) as FormSpec;
  try {
    await act(async () =>
      root.render(
        <AgentForm
          spec={spec}
          prefix="test"
          pending={false}
          error={null}
          onSubmit={() => {}}
          onCancel={() => {}}
        />,
      ),
    );
    expect(host.querySelector("input")!.value).toBe("Keep this");
    expect(host.querySelector('input[placeholder="Other…"]')).toBeNull();
  } finally {
    await act(async () => root.unmount());
    host.remove();
  }
});

for (const kind of ["question", "form", undefined] as const) {
  for (const type of ["select", "multiselect"] as const) {
    test(`${kind ?? "legacy"} ${type} only supports Other for questions`, async () => {
      const host = document.body.appendChild(document.createElement("div"));
      const root = createRoot(host);
      const submitted: unknown[] = [];
      const spec: FormSpec = {
        kind,
        title: "Choose",
        fields: [
          {
            name: "answer",
            label: "Answer",
            type,
            required: true,
            defaultValue: type === "multiselect" ? ["a"] : "a",
            options: [{ value: "a", label: "A" }],
          },
        ],
      };
      try {
        await act(async () =>
          root.render(
            <AgentForm
              spec={spec}
              prefix="test"
              pending={false}
              error={null}
              onSubmit={(values) => submitted.push(values)}
              onCancel={() => {}}
            />,
          ),
        );
        const others = [
          ...host.querySelectorAll<HTMLInputElement>(
            'input[placeholder="Other…"]',
          ),
        ];
        expect(others.length).toBe(kind === "question" ? 1 : 0);
        if (kind === "question") {
          const input = others[0]!;
          const submit = async () =>
            act(async () =>
              host
                .querySelector("form")!
                .dispatchEvent(
                  new Event("submit", { bubbles: true, cancelable: true }),
                ),
            );
          for (const text of ["a", "another", ""]) {
            await act(async () => {
              Object.getOwnPropertyDescriptor(
                HTMLInputElement.prototype,
                "value",
              )!.set!.call(input, text);
              input.dispatchEvent(new Event("input", { bubbles: true }));
            });
            expect(input.value).toBe(text);
            await submit();
          }
          expect(submitted).toEqual(
            type === "multiselect"
              ? [
                  { answer: ["a"] },
                  { answer: ["a", "another"] },
                  { answer: ["a"] },
                ]
              : [{ answer: "a" }, { answer: "another" }, {}],
          );
          await act(async () =>
            root.render(
              <AgentForm
                spec={spec}
                prefix="test"
                pending
                error={new Error("Please retry")}
                onSubmit={() => {}}
                onCancel={() => {}}
              />,
            ),
          );
          expect(input.disabled).toBe(true);
          expect(host.textContent).toContain("Please retry");
        }
      } finally {
        await act(async () => root.unmount());
        host.remove();
      }
    });
  }
}
