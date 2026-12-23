// Runs beside every page, in a world the page cannot see. It reports what goes wrong, where the
// page is scrolled to, and which links the user follows.
(() => {
  const app = window.webkit.messageHandlers.rushPage;
  const say = (kind, text) => app.postMessage(kind + "\n" + String(text).slice(0, 600));
  const beside = (url) => URL.canParse(url, location.href) &&
    new URL(url, location.href).host === location.host;
  const name = (url) => {
    try {
      return beside(url) ? decodeURIComponent(new URL(url, location.href).pathname.slice(1)) : url;
    } catch {
      return String(url);
    }
  };

  addEventListener("error", (event) => {
    const from = event.target;
    if (from instanceof Element) {
      // What it asked for elsewhere is told below, as blocked.
      const url = from.src || (from.href && from.href.baseVal) || from.href;
      if (url && beside(url)) {
        say("problem", `Could not load ${name(url)} (<${from.localName}>)`);
      }
      return;
    }
    const file = event.filename ? name(event.filename) : "";
    const place = event.lineno ? ` (${file ? file + ", " : ""}line ${event.lineno})` : "";
    say("problem", (event.message || "A script failed") + place);
  }, true);
  addEventListener("unhandledrejection", (event) => {
    const why = event.reason && (event.reason.message || event.reason);
    say("problem", "Unhandled promise rejection" + (why ? `: ${why}` : ""));
  });
  document.addEventListener("securitypolicyviolation", (event) => {
    const what = event.blockedURI || "a request";
    say("problem", `Blocked ${what} (${event.effectiveDirective}): pages run offline`);
  });

  if (window !== top) return;
  let told = false;
  addEventListener("scroll", () => {
    if (told) return;
    told = true;
    setTimeout(() => {
      told = false;
      say("scroll", `${scrollX} ${scrollY}`);
    }, 100);
  }, { passive: true });
  // The page's own handlers go first, and a click a script made up opens nothing.
  addEventListener("click", (event) => {
    const link = event.target instanceof Element && event.target.closest("a[href]");
    if (!link || !event.isTrusted || event.defaultPrevented) return;
    if (link.host === location.host && link.protocol === location.protocol) {
      if (link.pathname === location.pathname) return;
      event.preventDefault();
      say("file", name(link.href));
      return;
    }
    if (!/^(https?|mailto):$/.test(link.protocol)) return;
    event.preventDefault();
    say("link", link.href);
  });
})();
