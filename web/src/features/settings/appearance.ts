export type Appearance = "system" | "light" | "dark";
const key = "rushdino-web-appearance-v1";
const eventName = "rushdino-appearance-change";
export function getAppearance(): Appearance {
  const value = localStorage.getItem(key);
  return value === "light" || value === "dark" ? value : "system";
}
export function subscribeAppearance(listener: () => void) {
  window.addEventListener("storage", listener);
  window.addEventListener(eventName, listener);
  return () => {
    window.removeEventListener("storage", listener);
    window.removeEventListener(eventName, listener);
  };
}
function applyAppearance(appearance: Appearance) {
  document.documentElement.dataset.theme = appearance;
  document.documentElement.classList.toggle(
    "dark",
    appearance === "dark" ||
      (appearance === "system" &&
        window.matchMedia("(prefers-color-scheme: dark)").matches),
  );
}
export function initializeAppearance() {
  applyAppearance(getAppearance());
  window
    .matchMedia("(prefers-color-scheme: dark)")
    .addEventListener("change", () => applyAppearance(getAppearance()));
  window.addEventListener("storage", () => applyAppearance(getAppearance()));
}
export function changeAppearance(appearance: Appearance) {
  localStorage.setItem(key, appearance);
  applyAppearance(appearance);
  window.dispatchEvent(new Event(eventName));
}
