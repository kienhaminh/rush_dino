// Runs in every frame, in a script world the page's own code cannot reach.
// Speaks to the app directly (`rush` handler) and to the board through postMessage.
(() => {
  const app = (kind, data) => webkit.messageHandlers.rush.postMessage(JSON.stringify({ kind, ...data }));
  addEventListener("error", (e) => app("error", { text: String(e.message), line: e.lineno || 0 }));
  addEventListener("unhandledrejection", (e) => app("error", { text: "rejection: " + e.reason, line: 0 }));
  if (window === top) return;
  const path = (el) => {
    const out = [];
    for (; el && el !== document.body && el.parentElement; el = el.parentElement)
      out.unshift([...el.parentElement.children].indexOf(el));
    return out.join("/");
  };
  const find = (p) => p.split("/").filter(Boolean).reduce((el, i) => el && el.children[+i], document.body);
  const box = (el) => { const r = el.getBoundingClientRect(); return [r.x, r.y, r.width, r.height]; };
  const source = () => "<!doctype html>\n" + document.documentElement.outerHTML;
  let editing = null;
  const act = {
    pick({ x, y }) {
      const el = document.elementFromPoint(x, y);
      return el && { path: path(el), tag: el.localName, box: box(el), text: (el.textContent || "").trim().slice(0, 40) };
    },
    move({ path, dx, dy }) {
      const el = find(path);
      const m = /(-?[\d.]+)px(?: (-?[\d.]+)px)?/.exec(el.style.translate || "") || [0, 0, 0];
      el.style.translate = `${+m[1] + dx}px ${+(m[2] || 0) + dy}px`;
      return { box: box(el) };
    },
    edit({ path }) {
      editing = find(path);
      editing.contentEditable = "plaintext-only";
      editing.focus();
      getSelection().selectAllChildren(editing);
      return { focused: document.activeElement === editing, hasFocus: document.hasFocus() };
    },
    commit() {
      const text = editing.textContent;
      editing.removeAttribute("contenteditable");
      editing.blur();
      editing = null;
      return { text, html: source() };
    },
    html: () => ({ html: source() }),
    // Can the page's own code reach the app or the board from here?
    size: () => ({ nodes: document.querySelectorAll("*").length }),
  };
  addEventListener("message", (e) => {
    const { ask, id, args } = e.data || {};
    if (e.source !== parent || !act[ask]) return;
    let reply;
    try { reply = act[ask](args || {}); } catch (x) { reply = { failed: String(x) }; }
    parent.postMessage({ id, reply }, "*");
  });
})();
