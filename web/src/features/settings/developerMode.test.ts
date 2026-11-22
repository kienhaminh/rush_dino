import { GlobalRegistrator } from "@happy-dom/global-registrator";
import { afterAll, expect, test } from "bun:test";

GlobalRegistrator.register();
afterAll(() => GlobalRegistrator.unregister());
const { changeDeveloperMode, getDeveloperMode, subscribeDeveloperMode } =
  await import("./developerMode");

test("Developer mode is off until turned on, and notifies on change", () => {
  localStorage.clear();
  expect(getDeveloperMode()).toBe(false);
  let calls = 0;
  const unsubscribe = subscribeDeveloperMode(() => calls++);
  changeDeveloperMode(true);
  expect(getDeveloperMode()).toBe(true);
  changeDeveloperMode(false);
  expect(getDeveloperMode()).toBe(false);
  unsubscribe();
  expect(calls).toBe(2);
});
