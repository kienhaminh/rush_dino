// Runs first in a page that was exported as one file (`models/export/page.rs`). It gives the
// page's scripts the files they load, which are in the file with it, and `page.js` what the page
// kept, which from now on stays in the reader's browser.
(() => {
  const { files, root, kept, name } = "%GIVEN%";
  const base = /^(file|https?):/.test(document.baseURI) ? document.baseURI : "https://page.invalid/a/b/c/d/";
  // The place an address names, whichever way it is written.
  const place = (address) => {
    try {
      const url = new URL(String(address).replace(/^\/(?!\/)/, root), base);
      return url.origin + decodeURIComponent(url.pathname);
    } catch {
      return null;
    }
  };
  const given = new Map(Object.entries(files).map(([path, data]) =>
    [place(path.split("/").map(encodeURIComponent).join("/")), data]));
  const found = (address) => given.get(place(address));
  const isNear = (address) => place(address)?.startsWith(new URL(base).origin);

  const load = window.fetch;
  window.fetch = function (what, options) {
    const address = what instanceof Request ? what.url : what;
    const data = found(address);
    if (data) return load.call(window, data);
    if (/^(data|blob):/.test(address) || !isNear(address)) return load.call(window, what, options);
    return Promise.resolve(new Response(null, { status: 404 }));
  };
  const open = XMLHttpRequest.prototype.open;
  XMLHttpRequest.prototype.open = function (method, address, ...rest) {
    return open.call(this, method, found(address) ?? address, ...rest);
  };
  for (const [kind, property] of [[HTMLImageElement, "src"], [HTMLScriptElement, "src"], [HTMLLinkElement, "href"]]) {
    const { get, set } = Object.getOwnPropertyDescriptor(kind.prototype, property);
    Object.defineProperty(kind.prototype, property, {
      get,
      set(address) { set.call(this, found(address) ?? address); },
      enumerable: true,
      configurable: true,
    });
  }

  // What scripts write into the page names its files too.
  const inStyle = (css) => css.replace(/url\(\s*(["']?)([^"')]+)\1\s*\)/g, (whole, _, address) => {
    const data = found(address);
    return data ? `url("${data}")` : whole;
  });
  const mend = (element) => {
    if (element.matches("img, source, image, link, input")) {
      for (const attribute of ["src", "href", "xlink:href"]) {
        const data = element.hasAttribute(attribute) && found(element.getAttribute(attribute));
        if (data) element.setAttribute(attribute, data);
      }
    }
    const style = element.getAttribute("style");
    if (style?.includes("url(") && inStyle(style) !== style) element.setAttribute("style", inStyle(style));
    if (element.localName === "style" && inStyle(element.textContent) !== element.textContent) {
      element.textContent = inStyle(element.textContent);
    }
  };
  if (given.size) {
    new MutationObserver((changes) => {
      for (const { target, addedNodes } of changes) {
        if (!addedNodes.length && target.nodeType === Node.ELEMENT_NODE) mend(target);
        for (const node of addedNodes) {
          if (node.nodeType !== Node.ELEMENT_NODE) continue;
          mend(node);
          node.querySelectorAll("img, source, image, link, input, style, [style]").forEach(mend);
        }
      }
    }).observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ["src", "href", "style"] });
  }

  // The other files of My Space stayed there.
  addEventListener("click", (event) => {
    const link = event.composedPath().find((one) => one.localName === "a" && one.hasAttribute("href"));
    if (link && !/^\s*([#?]|(https?|mailto|tel|data|blob|javascript):)/i.test(link.getAttribute("href"))) event.preventDefault();
  });

  let store = null;
  let items = kept;
  try {
    store = window.localStorage;
    items = JSON.parse(store.getItem(name)) ?? kept;
  } catch { /* A browser may keep nothing for a file. */ }
  const rush = {
    kept: JSON.stringify(items),
    async postMessage(message) {
      const { do: what, changes } = JSON.parse(message);
      if (what !== "save") throw new Error("This works only in RushDino");
      for (const [key, text] of Object.entries(changes)) {
        if (text === null) delete items[key];
        else items[key] = text;
      }
      store?.setItem(name, JSON.stringify(items));
    },
  };
  Object.defineProperty(window, "webkit", { value: { messageHandlers: { rush } }, configurable: true });
})();
