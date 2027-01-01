// Runs in a page of My Space before its own scripts. It gives the page a `localStorage` that the
// app keeps in a file beside it, and `rush`, which calls the user's connectors and asks the bot.
// The page could change anything here, so what it may do is decided in the app.
(() => {
  const app = window.webkit.messageHandlers.rush;
  const request = (what) => app.postMessage(JSON.stringify(what));

  // Fits the file with room for its layout, so a page never fills it.
  const LIMIT = 1_000_000;
  const bytes = new TextEncoder();
  const size = (key, text) => bytes.encode(JSON.stringify([key, text])).length;

  // Read when the page first needs it: by then its own text has arrived.
  let items;
  let used = 0;
  const read = () => {
    if (items) return items;
    items = new Map();
    // A page that was exported has it in itself (`alone.js`).
    let kept = app.kept;
    if (kept === undefined) {
      const asked = new XMLHttpRequest();
      asked.open("GET", new URL("/.data", location.href), false);
      asked.send();
      kept = asked.responseText;
    }
    for (const [key, text] of Object.entries(JSON.parse(kept))) {
      items.set(key, text);
      used += size(key, text);
    }
    return items;
  };

  let changes;
  const change = (key, text) => {
    const had = read().get(key);
    if (had === text) return;
    const more = (text === undefined ? 0 : size(key, text)) - (had === undefined ? 0 : size(key, had));
    if (more > 0 && used + more > LIMIT) {
      throw new DOMException("A page keeps at most 1 MB of data", "QuotaExceededError");
    }
    used += more;
    if (text === undefined) items.delete(key);
    else items.set(key, text);
    if (!changes) {
      changes = new Map();
      queueMicrotask(() => {
        const all = Object.fromEntries(changes);
        changes = undefined;
        // The app says what went wrong.
        request({ do: "save", changes: all }).catch(() => {});
      });
    }
    changes.set(key, text ?? null);
  };

  const methods = {
    getItem: (key) => read().get(String(key)) ?? null,
    setItem: (key, text) => change(String(key), String(text)),
    removeItem: (key) => change(String(key), undefined),
    clear: () => [...read().keys()].forEach((key) => change(key, undefined)),
    key: (at) => [...read().keys()][at] ?? null,
  };
  const own = (key) => typeof key === "string" && read().has(key);
  const store = new Proxy(Object.create(Storage.prototype), {
    get(target, key) {
      if (key === "length") return read().size;
      if (Object.hasOwn(methods, key)) return methods[key];
      return own(key) ? items.get(key) : Reflect.get(target, key);
    },
    set(_, key, text) {
      methods.setItem(key, text);
      return true;
    },
    has: (target, key) => own(key) || Reflect.has(target, key),
    deleteProperty(_, key) {
      methods.removeItem(key);
      return true;
    },
    defineProperty(_, key, { value }) {
      methods.setItem(key, value);
      return true;
    },
    ownKeys: () => [...read().keys()],
    getOwnPropertyDescriptor: (_, key) => own(key)
      ? { value: items.get(key), writable: true, enumerable: true, configurable: true }
      : undefined,
  });
  Object.defineProperty(window, "localStorage", { get: () => store, enumerable: true, configurable: true });

  // Loads the page again, once the user is not in the middle of a word.
  const again = () => {
    const at = document.activeElement;
    if (document.hasFocus() && at && (at.isContentEditable || at.matches("input, textarea"))) {
      at.addEventListener("blur", () => setTimeout(again), { once: true });
    } else {
      location.reload();
    }
  };
  document.addEventListener("rush-again", again);

  // Someone else changed the data: a page that listens hears it as from another tab, and one that
  // does not starts again with it.
  let listens = false;
  const listen = window.addEventListener;
  window.addEventListener = function (type, ...rest) {
    if (type === "storage") listens = true;
    return listen.call(this ?? window, type, ...rest);
  };
  document.addEventListener("rush-data", ({ detail }) => {
    const heard = [];
    for (const [key, text] of Object.entries(JSON.parse(detail))) {
      const had = read().get(key) ?? null;
      if (had === text || changes?.has(key)) continue;
      used += (text === null ? 0 : size(key, text)) - (had === null ? 0 : size(key, had));
      if (text === null) items.delete(key);
      else items.set(key, text);
      heard.push({ key, oldValue: had, newValue: text, url: location.href });
    }
    if (!heard.length) return;
    if (!listens && !window.onstorage) return again();
    for (const one of heard) {
      const event = new StorageEvent("storage", one);
      Object.defineProperty(event, "storageArea", { value: store });
      window.dispatchEvent(event);
    }
  });

  const json = (text) => {
    const inside = /^```\w*\n([^]*?)\n?```$/.exec(text.trim());
    return JSON.parse(inside ? inside[1] : text);
  };
  const rush = {
    // The result of a connector's tool: its JSON as a value, or its text.
    async call(tool, input = {}) {
      const said = await request({ do: "call", tool: String(tool), input });
      try {
        return JSON.parse(said);
      } catch {
        return said;
      }
    },
    // The bot's answer to a question, as text, or as a value with `{ json: true }`.
    async ask(question, options) {
      const wanted = options?.json ? "\n\nAnswer with JSON only." : "";
      const said = await request({ do: "ask", question: question + wanted });
      if (!wanted) return said;
      try {
        return json(said);
      } catch {
        throw new Error(`The answer is not JSON: ${said.slice(0, 200)}`);
      }
    },
  };
  Object.defineProperty(window, "rush", { value: Object.freeze(rush) });
})();
