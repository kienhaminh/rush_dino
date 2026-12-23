// Runs beside a page of My Space, in a world the page cannot see. It tells the app what the user
// last clicked or entered and what stood around it. A page that wants to change something through
// a connector needs that: the app acts on what the user did, not on what a script says they did.
(() => {
  const app = window.webkit.messageHandlers.rushPage;
  const MOST = 1500;
  const CONTROLS = "button, a, label, summary, input, textarea, select, [role], [onclick]";
  const FIELDS = "input:not([type=password], [type=hidden]), textarea, select";

  // A box without a name of its own goes by the row it is in.
  const named = (el) => (el.getAttribute("aria-label") || el.labels?.[0]?.innerText || el.title ||
    el.placeholder || el.name || el.closest("li, tr")?.innerText || "").trim().slice(0, 200);
  const value = (el) => {
    if (el.matches("[type=checkbox], [type=radio]")) return el.checked ? "on" : "off";
    return el.matches("select") ? [...el.selectedOptions].map((one) => one.label).join(", ") : el.value;
  };
  // What it reads as, then what its fields hold.
  const text = (el) => {
    const fields = [...el.querySelectorAll(FIELDS)].map((one) => [named(one), value(one)])
      .filter(([name, now]) => name && now).map((one) => one.join(": "));
    return [(el.innerText || "").trim(), ...fields].filter(Boolean).join("\n");
  };

  const acted = (event) => {
    if (!event.isTrusted || (event.type === "keydown" && event.key !== "Enter")) return;
    const from = event.composedPath()[0];
    if (!(from instanceof Element)) return;
    const control = from.closest(CONTROLS) || from;
    let around = control.parentElement ? text(control.parentElement) : "";
    for (let up = control.parentElement?.parentElement; up; up = up.parentElement) {
      const wider = text(up);
      if (wider.length > MOST) break;
      around = wider;
    }
    const button = control.matches("[type=submit], [type=button]") && control.value;
    const words = (control.innerText || "").trim() || button || named(control) || control.localName;
    app.postMessage("act\n" + JSON.stringify({
      control: words.slice(0, 200),
      around: around.slice(0, MOST),
    }));
  };
  addEventListener("click", acted, true);
  addEventListener("keydown", acted, true);
})();
