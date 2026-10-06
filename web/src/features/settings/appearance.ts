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
export function initializeAppearance() {
  document.documentElement.dataset.theme = getAppearance();
}
export function changeAppearance(appearance: Appearance) {
  localStorage.setItem(key, appearance);
  document.documentElement.dataset.theme = appearance;
  window.dispatchEvent(new Event(eventName));
}
