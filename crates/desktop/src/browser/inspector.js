// Runs inside an isolated content world ("rushdino-browser-inspector").
// The web page cannot inspect, spoof, or block this script via CSP.
// Only pin anchor metadata, numbers, short badges, and visual status live here;
// chat text and bot replies are rendered strictly in native GPUI overlays.
(() => {
  if (globalThis.__rdBrowserInspector) return;
  const postRaw =
    typeof globalThis.__rdBrowserPost === "function"
      ? (msg) => globalThis.__rdBrowserPost(msg)
      : window.webkit?.messageHandlers?.rushBrowser
        ? (msg) => window.webkit.messageHandlers.rushBrowser.postMessage(msg)
        : null;
  if (!postRaw) return;

  const post = (kind, payload) => {
    try {
      const text = typeof payload === "string" ? payload : JSON.stringify(payload);
      postRaw(kind + "\n" + text);
    } catch {
      /* ignore transient serialization errors */
    }
  };

  let commentMode = false;
  let pins = [];
  let activePinId = null;
  let lastActivePos = null;
  let errorCount = 0;
  const MAX_ERRORS = 20;

  let host = null;
  let shadow = null;
  let hoverBox = null;
  let hoverTag = null;
  let dragBox = null;
  let pinLayer = null;
  const pinEls = new Map();

  let dragging = false;
  let dragStart = null;
  let hoveredEl = null;
  let rafScheduled = false;
  let selectionTimer = null;

  const STYLE_KEYS = [
    "display",
    "color",
    "background-color",
    "font-size",
    "font-weight",
    "padding",
    "border-radius",
  ];

  const ensureHost = () => {
    if (host && host.isConnected) return true;
    const root = document.documentElement || document.body;
    if (!root) return false;
    host = document.createElement("div");
    host.style.cssText =
      "position:fixed;inset:0;width:100vw;height:100vh;pointer-events:none;z-index:2147483647;margin:0;padding:0;border:0;background:transparent;";
    shadow = host.attachShadow({ mode: "closed" });
    const style = document.createElement("style");
    style.textContent = `
      * { box-sizing: border-box; font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", sans-serif; }
      .hover-box {
        position: fixed; display: none; pointer-events: none;
        border: 2px solid #ef4444; background: rgba(239, 68, 68, 0.08);
        border-radius: 4px;
      }
      .hover-tag {
        position: fixed; display: none; pointer-events: none;
        background: #18181b; color: #ffffff; font-size: 11px; font-weight: 500;
        padding: 2px 6px; border-radius: 4px; max-width: 240px;
        white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
        box-shadow: 0 2px 8px rgba(0, 0, 0, 0.25);
      }
      .drag-box {
        position: fixed; display: none; pointer-events: none;
        border: 2px dashed #ef4444; background: rgba(239, 68, 68, 0.12);
        border-radius: 4px;
      }
      .pins {
        position: fixed; inset: 0; pointer-events: none;
      }
      .pin {
        position: fixed; transform: translate(-50%, -50%);
        width: 24px; height: 24px; border-radius: 9999px;
        pointer-events: auto; cursor: pointer;
        border: 2px solid #ffffff;
        display: flex; align-items: center; justify-content: center;
        font-size: 11px; font-weight: 600; color: #ffffff;
        background: #27272a;
        box-shadow: 0 2px 10px rgba(0, 0, 0, 0.28);
        transition: transform 120ms ease;
        user-select: none;
        padding: 0;
      }
      .pin:hover { transform: translate(-50%, -50%) scale(1.12); }
      .pin.active { transform: translate(-50%, -50%) scale(1.18); outline: 2px solid #ef4444; outline-offset: 2px; }
      .pin.draft { background: #3f3f46; border-style: dashed; border-color: #f4f4f5; }
      .pin.waiting { background: #d97706; animation: rd-pulse 1.4s ease-in-out infinite; }
      .pin.replied { background: #2563eb; }
      .pin.sent { background: #18181b; }
      .pin .dot {
        position: absolute; top: -2px; right: -2px;
        width: 8px; height: 8px; border-radius: 9999px;
        background: #ef4444; border: 1.5px solid #ffffff;
      }
      @keyframes rd-pulse {
        0%, 100% { box-shadow: 0 2px 10px rgba(217, 119, 6, 0.35), 0 0 0 0 rgba(217, 119, 6, 0.45); }
        50% { box-shadow: 0 2px 10px rgba(217, 119, 6, 0.35), 0 0 0 6px rgba(217, 119, 6, 0); }
      }
    `;
    hoverBox = document.createElement("div");
    hoverBox.className = "hover-box";
    hoverTag = document.createElement("div");
    hoverTag.className = "hover-tag";
    dragBox = document.createElement("div");
    dragBox.className = "drag-box";
    pinLayer = document.createElement("div");
    pinLayer.className = "pins";

    shadow.append(style, hoverBox, hoverTag, dragBox, pinLayer);
    root.appendChild(host);
    return true;
  };

  const escapeIdent = (s) => {
    try {
      return CSS.escape(s);
    } catch {
      return s.replace(/[^a-zA-Z0-9_-]/g, "\\$&");
    }
  };

  const buildSelector = (el) => {
    if (!el || el.nodeType !== 1) return "";
    if (el.id) {
      const idSel = "#" + escapeIdent(el.id);
      try {
        if (document.querySelectorAll(idSel).length === 1) return idSel;
      } catch { /* ignore */ }
    }
    const testId = el.getAttribute("data-testid");
    if (testId) {
      const sel = `[data-testid="${testId.replace(/"/g, '\\"')}"]`;
      try {
        if (document.querySelectorAll(sel).length === 1) return sel;
      } catch { /* ignore */ }
    }
    const parts = [];
    let cur = el;
    let depth = 0;
    while (cur && cur.nodeType === 1 && cur !== document.body && cur !== document.documentElement && depth < 5) {
      let part = cur.localName;
      if (cur.id) {
        part = "#" + escapeIdent(cur.id);
        parts.unshift(part);
        break;
      }
      const cls = [...cur.classList]
        .filter((c) => c && c.length < 36 && !/^\d/.test(c))
        .slice(0, 2);
      if (cls.length) part += "." + cls.map(escapeIdent).join(".");
      const parent = cur.parentElement;
      if (parent) {
        const siblings = [...parent.children].filter((s) => s.localName === cur.localName);
        if (siblings.length > 1) {
          part += `:nth-of-type(${siblings.indexOf(cur) + 1})`;
        }
      }
      parts.unshift(part);
      const joined = parts.join(" > ");
      try {
        if (document.querySelectorAll(joined).length === 1) return joined;
      } catch { /* ignore */ }
      cur = parent;
      depth += 1;
    }
    return parts.join(" > ");
  };

  const elementLabel = (el) => {
    if (!el) return "";
    const aria = (el.getAttribute("aria-label") || "").trim();
    if (aria) return aria.slice(0, 60);
    const placeholder = (el.getAttribute("placeholder") || "").trim();
    if (placeholder) return placeholder.slice(0, 60);
    const alt = (el.getAttribute("alt") || "").trim();
    if (alt) return alt.slice(0, 60);
    const txt = (el.innerText || el.textContent || "").replace(/\s+/g, " ").trim();
    if (txt) return txt.slice(0, 60);
    return el.localName || "element";
  };

  const elementStyles = (el) => {
    const out = {};
    if (!el) return out;
    const cs = getComputedStyle(el);
    for (const k of STYLE_KEYS) {
      const v = cs.getPropertyValue(k);
      if (v) out[k] = v;
    }
    return out;
  };

  const targetAtPoint = (x, y) => {
    const prev = host ? host.style.display : "";
    if (host) host.style.display = "none";
    const el = document.elementFromPoint(x, y);
    if (host) host.style.display = prev;
    if (!el || el === host) return document.body || document.documentElement;
    return el;
  };

  const hideHover = () => {
    if (hoverBox) hoverBox.style.display = "none";
    if (hoverTag) hoverTag.style.display = "none";
  };

  const showHover = (el) => {
    if (!ensureHost() || !el) return hideHover();
    const r = el.getBoundingClientRect();
    if (r.width < 1 || r.height < 1) return hideHover();
    hoverBox.style.display = "block";
    hoverBox.style.left = r.left + "px";
    hoverBox.style.top = r.top + "px";
    hoverBox.style.width = r.width + "px";
    hoverBox.style.height = r.height + "px";

    const tagText = `${el.localName} ${Math.round(r.width)}x${Math.round(r.height)}`;
    hoverTag.textContent = tagText;
    hoverTag.style.display = "block";
    const top = r.top >= 26 ? r.top - 24 : Math.min(window.innerHeight - 24, r.bottom + 4);
    hoverTag.style.left = Math.max(4, Math.min(window.innerWidth - 180, r.left)) + "px";
    hoverTag.style.top = top + "px";
  };

  const emitPick = (el, clientX, clientY, region) => {
    const r = el.getBoundingClientRect();
    const w = Math.max(r.width, 1);
    const h = Math.max(r.height, 1);
    const relX = Math.max(0, Math.min(1, (clientX - r.left) / w));
    const relY = Math.max(0, Math.min(1, (clientY - r.top) / h));
    const text = (el.innerText || el.textContent || "").replace(/\s+/g, " ").trim().slice(0, 300);
    hideHover();
    if (dragBox) dragBox.style.display = "none";
    post("picked", {
      url: location.href,
      title: document.title || "",
      selector: buildSelector(el),
      tag: el.localName || "element",
      label: elementLabel(el),
      text,
      aria_label: (el.getAttribute("aria-label") || "").trim().slice(0, 120),
      styles: elementStyles(el),
      rect: [r.left, r.top, r.width, r.height],
      rel: [relX, relY],
      doc: [clientX + window.scrollX, clientY + window.scrollY],
      viewport: [Math.round(window.innerWidth), Math.round(window.innerHeight)],
      region: region || null,
    });
  };

  const pinScreenPos = (pin) => {
    if (pin.selector) {
      try {
        const el = document.querySelector(pin.selector);
        if (el) {
          const r = el.getBoundingClientRect();
          if (r.width > 0 || r.height > 0) {
            const x = r.left + r.width * (pin.rel?.[0] ?? 0.5);
            const y = r.top + r.height * (pin.rel?.[1] ?? 0.5);
            const visible = x >= -24 && x <= window.innerWidth + 24 && y >= -24 && y <= window.innerHeight + 24;
            return { x, y, visible };
          }
        }
      } catch { /* fall back to document coordinates */ }
    }
    const x = (pin.doc?.[0] ?? 0) - window.scrollX;
    const y = (pin.doc?.[1] ?? 0) - window.scrollY;
    const visible = x >= -24 && x <= window.innerWidth + 24 && y >= -24 && y <= window.innerHeight + 24;
    return { x, y, visible };
  };

  const layoutPins = () => {
    rafScheduled = false;
    if (!pins.length && !pinEls.size) return;
    if (!ensureHost()) return;
    const activeIds = new Set(pins.map((p) => p.id));
    for (const [id, el] of pinEls) {
      if (!activeIds.has(id)) {
        el.remove();
        pinEls.delete(id);
      }
    }
    for (const pin of pins) {
      let btn = pinEls.get(pin.id);
      if (!btn) {
        btn = document.createElement("button");
        btn.type = "button";
        btn.addEventListener("click", (e) => {
          e.preventDefault();
          e.stopPropagation();
          const pos = pinScreenPos(pin);
          post("pin_click", { pin_id: pin.id, x: pos.x, y: pos.y });
        });
        pinLayer.appendChild(btn);
        pinEls.set(pin.id, btn);
      }
      const cls = ["pin", pin.state || "sent"];
      if (pin.id === activePinId) cls.push("active");
      btn.className = cls.join(" ");
      btn.textContent = pin.badge || String(pin.number);
      if (pin.state === "replied") {
        const dot = document.createElement("span");
        dot.className = "dot";
        btn.appendChild(dot);
      }
      const pos = pinScreenPos(pin);
      btn.style.display = pos.visible ? "flex" : "none";
      btn.style.left = pos.x + "px";
      btn.style.top = pos.y + "px";

      if (pin.id === activePinId) {
        const rounded = `${Math.round(pos.x)},${Math.round(pos.y)},${pos.visible ? 1 : 0}`;
        if (rounded !== lastActivePos) {
          lastActivePos = rounded;
          post("pin_pos", { pin_id: pin.id, x: pos.x, y: pos.y, visible: pos.visible });
        }
      }
    }
  };

  const scheduleLayout = () => {
    if (rafScheduled) return;
    rafScheduled = true;
    requestAnimationFrame(layoutPins);
  };

  const isFromHost = (e) => host && e.composedPath().includes(host);

  const isEditable = (el) =>
    el && (el.isContentEditable || ["input", "textarea", "select"].includes((el.localName || "").toLowerCase()));

  addEventListener("pointermove", (e) => {
    if (!commentMode || isFromHost(e)) return;
    if (dragging && dragStart) {
      const left = Math.min(dragStart.x, e.clientX);
      const top = Math.min(dragStart.y, e.clientY);
      const width = Math.abs(e.clientX - dragStart.x);
      const height = Math.abs(e.clientY - dragStart.y);
      if (width >= 12 || height >= 12) {
        hideHover();
        ensureHost();
        dragBox.style.display = "block";
        dragBox.style.left = left + "px";
        dragBox.style.top = top + "px";
        dragBox.style.width = width + "px";
        dragBox.style.height = height + "px";
      }
      return;
    }
    const el = targetAtPoint(e.clientX, e.clientY);
    hoveredEl = el;
    showHover(el);
  }, true);

  addEventListener("pointerdown", (e) => {
    if (isFromHost(e)) return;
    if (commentMode && e.button === 0) {
      dragging = true;
      dragStart = { x: e.clientX, y: e.clientY };
      e.preventDefault();
      e.stopPropagation();
    }
  }, true);

  addEventListener("pointerup", (e) => {
    if (isFromHost(e)) return;
    if (commentMode && dragging && dragStart) {
      const dx = Math.abs(e.clientX - dragStart.x);
      const dy = Math.abs(e.clientY - dragStart.y);
      const start = dragStart;
      dragging = false;
      dragStart = null;
      e.preventDefault();
      e.stopPropagation();
      if (dx >= 12 || dy >= 12) {
        const left = Math.min(start.x, e.clientX);
        const top = Math.min(start.y, e.clientY);
        const el = targetAtPoint(left + dx / 2, top + dy / 2);
        emitPick(el, left + dx / 2, top + dy / 2, [left, top, dx, dy]);
      } else {
        const el = targetAtPoint(e.clientX, e.clientY);
        emitPick(el, e.clientX, e.clientY, null);
      }
      return;
    }
  }, true);

  addEventListener("click", (e) => {
    if (isFromHost(e)) return;
    if (commentMode) {
      e.preventDefault();
      e.stopPropagation();
      return;
    }
    // Alt+Click quick pick even when comment mode is off (outside editable inputs).
    if (e.altKey && e.button === 0 && !isEditable(e.target)) {
      e.preventDefault();
      e.stopPropagation();
      const el = targetAtPoint(e.clientX, e.clientY);
      emitPick(el, e.clientX, e.clientY, null);
    }
  }, true);

  addEventListener("scroll", scheduleLayout, { capture: true, passive: true });
  addEventListener("resize", scheduleLayout, { passive: true });

  const startObserver = () => {
    const root = document.documentElement;
    if (!root) return;
    new MutationObserver(scheduleLayout).observe(root, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ["class", "style"],
    });
  };
  if (document.documentElement) startObserver();
  else addEventListener("DOMContentLoaded", startObserver, { once: true });

  // Passive page error reporting (capped per load).
  addEventListener("error", (event) => {
    if (errorCount >= MAX_ERRORS) return;
    const from = event.target;
    if (from instanceof Element) {
      const url = from.src || (from.href && from.href.baseVal) || from.href;
      if (url) {
        errorCount += 1;
        post("error", `Failed to load <${from.localName}>: ${String(url).slice(0, 200)}`);
      }
      return;
    }
    errorCount += 1;
    const place = event.lineno ? ` (line ${event.lineno})` : "";
    post("error", `${String(event.message || "Script error").slice(0, 280)}${place}`);
  }, true);

  addEventListener("unhandledrejection", (event) => {
    if (errorCount >= MAX_ERRORS) return;
    errorCount += 1;
    const why = event.reason && (event.reason.message || String(event.reason));
    post("error", `Unhandled promise rejection: ${String(why || "unknown").slice(0, 260)}`);
  });

  // Debounced text selection notification for "Comment on Selection".
  document.addEventListener("selectionchange", () => {
    clearTimeout(selectionTimer);
    selectionTimer = setTimeout(() => {
      const text = (window.getSelection()?.toString() || "").replace(/\s+/g, " ").trim().slice(0, 500);
      post("selection", text);
    }, 220);
  });

  globalThis.__rdBrowserInspector = {
    setMode(on) {
      commentMode = Boolean(on);
      dragging = false;
      dragStart = null;
      if (!commentMode) {
        hideHover();
        if (dragBox) dragBox.style.display = "none";
      } else {
        ensureHost();
        if (hoveredEl) showHover(hoveredEl);
      }
      if (document.documentElement) {
        document.documentElement.style.cursor = commentMode ? "crosshair" : "";
      }
    },
    setPins(nextPins, nextActiveId) {
      pins = Array.isArray(nextPins) ? nextPins : [];
      activePinId = nextActiveId || null;
      lastActivePos = null;
      layoutPins();
    },
    setActivePin(nextActiveId) {
      activePinId = nextActiveId || null;
      lastActivePos = null;
      layoutPins();
    },
    resetErrors() {
      errorCount = 0;
    },
  };
})();
